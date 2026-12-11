//! Physical append-only occurrence indexes verified against the installed plan.

use std::collections::BTreeMap;

use commonfabric_core_engine::CompiledPlan;
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::{Map, Value};

use crate::{Failure, Result};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Descriptor {
    order_field: String,
    parent_field: String,
}

#[derive(Clone)]
pub(super) struct Layout {
    order_field: String,
    parent_field: String,
    limit: Option<u32>,
}

pub(super) fn parse(
    source: &str,
    plan: &CompiledPlan,
) -> std::result::Result<BTreeMap<String, Layout>, String> {
    let source: BTreeMap<String, Descriptor> =
        serde_json::from_str(source).map_err(|e| e.to_string())?;
    source
        .into_iter()
        .map(|(name, descriptor)| {
            let field_name = |name: &str| {
                !name.is_empty()
                    && name
                        .bytes()
                        .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
            };
            if !field_name(&descriptor.order_field) || !field_name(&descriptor.parent_field) {
                return Err(format!("Invalid collection field name in `{name}`"));
            }
            let limit = plan
                .append_collection_window(&name, &descriptor.order_field, &descriptor.parent_field)
                .ok_or_else(|| {
                    format!(
                        "Collection descriptor does not match the verified append plan for `{name}`"
                    )
                })?;
            Ok((
                name,
                Layout {
                    order_field: descriptor.order_field,
                    parent_field: descriptor.parent_field,
                    limit,
                },
            ))
        })
        .collect()
}

pub(super) fn install_schema(db: &Connection) -> Result<()> {
    db.execute_batch("
        CREATE TABLE IF NOT EXISTS crr_inline_layout (
            workload TEXT NOT NULL, relation TEXT NOT NULL, order_field TEXT NOT NULL, parent_field TEXT NOT NULL,
            PRIMARY KEY(workload,relation)
        ) STRICT, WITHOUT ROWID;
        CREATE TABLE IF NOT EXISTS crr_inline_occurrence (
            workload TEXT NOT NULL, scope TEXT NOT NULL, relation TEXT NOT NULL, id TEXT NOT NULL,
            order_value INTEGER NOT NULL, parent TEXT,
            PRIMARY KEY(workload,scope,relation,id),
            FOREIGN KEY(workload,scope,relation,id) REFERENCES rows(workload,scope,relation,row_key) ON DELETE CASCADE,
            FOREIGN KEY(workload,scope,relation,parent) REFERENCES rows(workload,scope,relation,row_key)
        ) STRICT, WITHOUT ROWID;
        CREATE INDEX IF NOT EXISTS crr_inline_occurrence_order
          ON crr_inline_occurrence(workload,scope,relation,order_value,id);
        CREATE INDEX IF NOT EXISTS crr_inline_occurrence_thread
          ON crr_inline_occurrence(workload,scope,relation,parent,order_value,id);

        CREATE TRIGGER IF NOT EXISTS crr_inline_on_insert
        AFTER INSERT ON rows WHEN EXISTS (
            SELECT 1 FROM crr_inline_layout WHERE workload=new.workload AND relation=new.relation
        ) BEGIN
            INSERT INTO crr_inline_occurrence
              SELECT new.workload,new.scope,new.relation,new.row_key,
                CASE json_type(new.body, '$.\"'||order_field||'\"')
                  WHEN 'integer' THEN json_extract(new.body, '$.\"'||order_field||'\"')
                  ELSE RAISE(ABORT,'A collection occurrence needs an integer order')
                END,
                CASE
                  WHEN json_extract(new.body, '$.\"'||parent_field||'\"')='' THEN NULL
                  WHEN EXISTS(
                    SELECT 1 FROM rows AS parent WHERE parent.workload=new.workload
                        AND parent.scope=new.scope AND parent.relation=new.relation
                        AND parent.row_key=json_extract(new.body, '$.\"'||parent_field||'\"')
                        AND json_extract(parent.body, '$.\"'||parent_field||'\"')=''
                  ) THEN json_extract(new.body, '$.\"'||parent_field||'\"')
                  ELSE RAISE(ABORT,'A collection reply needs a root in the same scope')
                END
              FROM crr_inline_layout WHERE workload=new.workload AND relation=new.relation;
        END;
        CREATE TRIGGER IF NOT EXISTS crr_inline_no_move
        BEFORE UPDATE OF body ON rows WHEN EXISTS (
            SELECT 1 FROM crr_inline_layout WHERE workload=new.workload AND relation=new.relation
            AND (json_extract(new.body, '$.\"'||order_field||'\"') IS NOT json_extract(old.body, '$.\"'||order_field||'\"')
              OR json_extract(new.body, '$.\"'||parent_field||'\"') IS NOT json_extract(old.body, '$.\"'||parent_field||'\"'))
        ) BEGIN
            SELECT RAISE(ABORT,'An append-only collection cannot retarget or move a row');
        END;
    ")?;
    Ok(())
}

pub(super) fn install(
    db: &mut Connection,
    workload: &str,
    layouts: &BTreeMap<String, Layout>,
) -> Result<()> {
    let tx = db.transaction()?;
    install_in(&tx, workload, layouts)?;
    tx.commit()?;
    Ok(())
}

pub(super) fn install_in(
    tx: &rusqlite::Transaction<'_>,
    workload: &str,
    layouts: &BTreeMap<String, Layout>,
) -> Result<()> {
    let installed = tx
        .prepare_cached("SELECT relation FROM crr_inline_layout WHERE workload=?")?
        .query_map([workload], |row| row.get::<_, String>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if installed
        .iter()
        .any(|relation| !layouts.contains_key(relation))
    {
        return Err(Failure::new(
            409,
            "The append collection layout was removed",
        ));
    }
    for (relation, layout) in layouts {
        let columns = (&layout.order_field, &layout.parent_field);
        let held = tx.query_row(
            "SELECT order_field,parent_field FROM crr_inline_layout WHERE workload=? AND relation=?",
            params![workload, relation],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
        ).optional()?;
        if let Some((order, parent)) = held {
            if (&order, &parent) != columns {
                return Err(Failure::new(409, "The append collection layout changed"));
            }
            continue;
        }
        let order = format!("$.\"{}\"", columns.0);
        let parent = format!("$.\"{}\"", columns.1);
        let invalid: bool = tx.query_row(
            "SELECT EXISTS(
                SELECT 1 FROM rows AS child WHERE workload=?1 AND relation=?2 AND (
                  json_type(child.body,?3) IS NOT 'integer'
                  OR json_type(child.body,?4) IS NOT 'text'
                  OR (json_extract(child.body,?4)<>'' AND NOT EXISTS (
                    SELECT 1 FROM rows AS root WHERE root.workload=?1 AND root.relation=?2
                       AND root.scope=child.scope AND root.row_key=json_extract(child.body,?4)
                       AND json_extract(root.body,?4)=''
                  ))
                )
            )",
            params![workload, relation, order, parent],
            |row| row.get(0),
        )?;
        if invalid {
            return Err(Failure::new(
                500,
                "Stored rows disagree with the installed collection layout",
            ));
        }
        tx.execute(
            "INSERT INTO crr_inline_layout VALUES(?,?,?,?)",
            params![workload, relation, columns.0, columns.1],
        )?;
        tx.execute(
            "INSERT INTO crr_inline_occurrence
             SELECT workload,scope,relation,row_key,json_extract(body,?3),nullif(json_extract(body,?4),'')
             FROM rows WHERE workload=?1 AND relation=?2",
            params![workload,relation,order,parent],
        )?;
    }
    Ok(())
}

const LOAD_ORDERED: &str = "SELECT occurrence.id,row.body FROM crr_inline_occurrence AS occurrence
               JOIN rows AS row ON row.workload=occurrence.workload AND row.scope=occurrence.scope
                 AND row.relation=occurrence.relation AND row.row_key=occurrence.id
               WHERE occurrence.workload=? AND occurrence.scope=? AND occurrence.relation=?
               ORDER BY occurrence.order_value,occurrence.id LIMIT ?";

pub(super) fn load(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    layouts: &BTreeMap<String, Layout>,
) -> Result<Value> {
    let mut relations = BTreeMap::<&str, Map<String, Value>>::new();
    for (relation, layout) in layouts {
        let mut statement = tx.prepare_cached(LOAD_ORDERED)?;
        let mut rows = statement.query(params![
            workload,
            scope,
            relation,
            layout.limit.map_or(-1_i64, i64::from)
        ])?;
        let selected = relations.entry(relation).or_default();
        while let Some(row) = rows.next()? {
            let body: String = row.get(1)?;
            selected.insert(row.get(0)?, serde_json::from_str(&body)?);
        }
    }
    Ok(serde_json::to_value(relations)?)
}

pub(super) const THREAD_ROWS: usize = 51;
const SUBSCRIPTION_BYTES: usize = 512 * 1024;

const LOAD_CHILDREN: &str = "SELECT occurrence.id,row.body FROM crr_inline_occurrence AS occurrence
    JOIN rows AS row ON row.workload=occurrence.workload AND row.scope=occurrence.scope
      AND row.relation=occurrence.relation AND row.row_key=occurrence.id
    WHERE occurrence.workload=? AND occurrence.scope=? AND occurrence.relation=? AND occurrence.parent=?
    ORDER BY occurrence.order_value,occurrence.id LIMIT ?5";

pub(super) fn load_thread(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    relation: &str,
    root: &str,
    bounded: bool,
) -> Result<Value> {
    let mut budget = if bounded {
        SUBSCRIPTION_BYTES
    } else {
        usize::MAX
    };
    let mut statement = tx.prepare_cached(
        "SELECT row.body FROM crr_inline_occurrence AS occurrence
          JOIN rows AS row ON row.workload=occurrence.workload AND row.scope=occurrence.scope
            AND row.relation=occurrence.relation AND row.row_key=occurrence.id
          WHERE occurrence.workload=? AND occurrence.scope=? AND occurrence.relation=?
            AND occurrence.id=? AND occurrence.parent IS NULL",
    )?;
    let mut root_rows = statement.query(params![workload, scope, relation, root])?;
    let root_row = root_rows
        .next()?
        .ok_or_else(|| Failure::new(404, "Unknown collection root"))?;
    let mut selected = Map::new();
    selected.insert(root.to_owned(), thread_body(root_row, 0, &mut budget)?);
    let mut children = tx.prepare_cached(LOAD_CHILDREN)?;
    let mut rows = children.query(params![workload, scope, relation, root, THREAD_ROWS - 1])?;
    while let Some(row) = rows.next()? {
        selected.insert(row.get(0)?, thread_body(row, 1, &mut budget)?);
    }
    Ok(serde_json::json!({relation: selected}))
}

fn thread_body(row: &rusqlite::Row<'_>, column: usize, budget: &mut usize) -> Result<Value> {
    let value = row.get_ref(column)?;
    let bytes = value.as_bytes().map_err(Failure::internal)?;
    *budget = budget
        .checked_sub(bytes.len())
        .ok_or_else(|| Failure::new(413, "Related record window is too large"))?;
    Ok(serde_json::from_slice(bytes)?)
}

const MAX_ORDERED: &str = "SELECT order_value FROM crr_inline_occurrence
        WHERE workload=? AND scope=? AND relation=? ORDER BY order_value DESC LIMIT 1";

pub(super) fn max_integer(
    tx: &Transaction<'_>,
    workload: &str,
    scope: &str,
    relation: &str,
    field: &str,
    layouts: &BTreeMap<String, Layout>,
) -> rusqlite::Result<Option<i64>> {
    if layouts
        .get(relation)
        .is_none_or(|layout| layout.order_field != field)
    {
        return Ok(None);
    }
    tx.prepare_cached(MAX_ORDERED)?
        .query_row(params![workload, scope, relation], |row| row.get(0))
        .optional()
        .map(|maximum| Some(maximum.unwrap_or(0)))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        Event,
        sequencer::Admission,
        store::{Program, Store, batch_tests::TempDirectory, snapshot},
    };
    use rusqlite::StatementStatus;
    use serde_json::json;
    use uuid::Uuid;

    fn program(limit: Option<u32>, layout: bool) -> Program {
        let plan: Value = if let Some(limit) = limit {
            let archived: Value = serde_json::from_str(include_str!(
                "../../../../../row-patterns/playable/history/fabrichat-v3.json"
            ))
            .unwrap();
            let mut plan = archived["plan"].clone();
            plan["view"]["messages"]["limit"] = json!(limit);
            plan
        } else {
            serde_json::from_str(crate::FABRICHAT_PLAN).unwrap()
        };
        let program = Program::load(plan, false, false).unwrap();
        if layout {
            program
                .with_collection_layouts(crate::FABRICHAT_COLLECTIONS)
                .unwrap()
        } else {
            program
        }
    }

    #[test]
    fn compiler_sidecar_rejects_a_nonappend_program() {
        let declared = program(None, false);
        assert!(
            declared
                .clone()
                .with_collection_layouts(crate::FABRICHAT_COLLECTIONS)
                .is_ok()
        );
        assert!(
            declared
                .with_collection_layouts(
                    r#"{"messages":{"orderField":"text","parentField":"replyTo"}}"#
                )
                .is_err()
        );
        let mut bad: Value = serde_json::from_str(crate::FABRICHAT_PLAN).unwrap();
        bad["events"]["remove"] =
            json!([{"op":"delete","table":"messages","key":{"$":"arg","name":"id"}}]);
        assert!(
            Program::load(bad, false, false)
                .unwrap()
                .with_collection_layouts(crate::FABRICHAT_COLLECTIONS)
                .is_err()
        );
    }

    #[test]
    fn an_edit_can_keep_but_cannot_change_the_indexed_position() {
        let edited: Value = serde_json::from_str(crate::FABRICHAT_PLAN).unwrap();
        let verified = CompiledPlan::compile(edited.clone()).unwrap();
        assert!(
            verified
                .append_collection_window("messages", "sequence", "replyTo")
                .is_some()
        );
        for (field, replacement) in [
            ("sequence", json!(1)),
            (
                "replyTo",
                json!({"$":"get","table":"messages",
                "key":{"$":"arg","name":"different"},"field":"replyTo"}),
            ),
        ] {
            let mut changed = edited.clone();
            let put = changed["events"]["editMessage"]
                .as_array_mut()
                .unwrap()
                .iter_mut()
                .find(|step| step["op"] == "put" && step["table"] == "messages")
                .unwrap();
            put["fields"][field] = replacement;
            let candidate = CompiledPlan::compile(changed).unwrap();
            assert!(
                candidate
                    .append_collection_window("messages", "sequence", "replyTo")
                    .is_none()
            );
        }
    }

    #[test]
    fn reopens_old_rooms_and_maintains_the_compiled_index_in_native_commits() {
        let mut costs = vec![];
        let mut read_costs = vec![];
        let mut thread_costs = vec![];
        for size in [120, 10_000] {
            let scratch = TempDirectory::new();
            let path = scratch.0.join("fab-collections.sqlite");
            let mut old = Store::open(
                &path,
                [("fabrichat".into(), program(Some(50), false))].into(),
            )
            .unwrap();
            let (actor, token) = old.register().unwrap();
            old.read("fabrichat", &actor, None).unwrap();
            let tx = old.db.transaction().unwrap();
            {
                let mut insert = tx
                    .prepare("INSERT INTO rows VALUES('fabrichat','','messages',?,?)")
                    .unwrap();
                for n in 1..=size {
                    let body = json!({"issuer":"synthetic","text":format!("Message {n}"),"sequence":n,"replyTo":""});
                    insert
                        .execute(params![format!("old-{n}"), body.to_string()])
                        .unwrap();
                }
            }
            tx.commit().unwrap();
            drop(old);

            let mut store = Store::open(
                &path,
                [("fabrichat".into(), program(Some(50), true))].into(),
            )
            .unwrap();
            let send = |root| Admission {
                fence: None,
                incoming: None,
                attachments: None,
                token: Some(token.clone()),
                event: Event {
                    id: Uuid::new_v4(),
                    workload: "fabrichat".into(),
                    action: "reply".into(),
                    args: json!({"text":"Reply","rootId":root}),
                    instance: None,
                },
                reply: tokio::sync::oneshot::channel().0,
            };
            let refused = store.submit(&[send("absent")]).unwrap().remove(0).unwrap();
            assert_eq!(refused.status, 422);
            let accepted = store.submit(&[send("old-1")]).unwrap().remove(0).unwrap();
            assert_eq!(accepted.status, 200);
            let parent: String = store.db.query_row(
                "SELECT parent FROM crr_inline_occurrence WHERE workload='fabrichat' AND order_value=?",
                [size+1], |row| row.get(0),
            ).unwrap();
            assert_eq!(parent, "old-1");

            let view = store.read("fabrichat", &actor, None).unwrap().reply["view"].clone();
            let tx = store.db.transaction().unwrap();
            let native = &store.programs["fabrichat"];
            let expected = native.compiled.evaluate(json!({
                "op":"read","snapshot":snapshot(&tx,"fabrichat","").unwrap(),
                "actor":{"id":actor,"role":"writer"}
            }))["view"]
                .clone();
            assert_eq!(view, expected);
            assert_eq!(view["messages"].as_array().unwrap().len(), 50);

            let mut measure = tx.prepare(MAX_ORDERED).unwrap();
            assert_eq!(
                measure
                    .query_row(["fabrichat", "", "messages"], |row| row.get::<_, i64>(0))
                    .unwrap(),
                size + 1
            );
            costs.push(measure.get_status(StatementStatus::VmStep));
            let mut select = tx.prepare(LOAD_ORDERED).unwrap();
            let mut rows = select
                .query(params!["fabrichat", "", "messages", 50])
                .unwrap();
            let mut count = 0;
            while rows.next().unwrap().is_some() {
                count += 1;
            }
            drop(rows);
            assert_eq!(count, 50);
            read_costs.push(select.get_status(StatementStatus::VmStep));
            let mut children = tx.prepare(LOAD_CHILDREN).unwrap();
            assert_eq!(
                children
                    .query_map(
                        params!["fabrichat", "", "messages", "old-1", THREAD_ROWS - 1],
                        |row| row.get::<_, String>(0)
                    )
                    .unwrap()
                    .collect::<rusqlite::Result<Vec<_>>>()
                    .unwrap()
                    .len(),
                1
            );
            thread_costs.push(children.get_status(StatementStatus::VmStep));
            drop(children);
            assert_eq!(
                load_thread(&tx, "fabrichat", "", "messages", "old-1", false).unwrap()["messages"]
                    .as_object()
                    .unwrap()
                    .len(),
                2,
            );
            drop(select);
            drop(measure);
            drop(tx);
            drop(store);
            assert!(
                Store::open(
                    &path,
                    [("fabrichat".into(), program(Some(50), false))].into(),
                )
                .is_err()
            );
        }
        assert_eq!(
            read_costs[0], read_costs[1],
            "Indexed view window depends on history: {read_costs:?}"
        );
        assert_eq!(thread_costs[0], thread_costs[1]);
        println!(
            "SQLite VM steps at 120 and 10,000 rows: append maximum {costs:?}; 50-row window {read_costs:?}; thread children {thread_costs:?}"
        );
        assert_eq!(
            costs[0], costs[1],
            "Indexed append maximum depends on history: {costs:?}"
        );
    }
}
