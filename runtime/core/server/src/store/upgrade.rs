//! Atomic cutovers of compatible local plans in a populated space.

use std::collections::{BTreeMap, BTreeSet};

use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior, params};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[path = "session_state.rs"]
pub(super) mod session_state;

use super::{Program, Store};
use crate::{Failure, Result};

const LUNCH_V3: &str = "90083d2854ac5faac23d1493e54ed72ce5675ac5307af363e9b9cbb477dbbad0";
const LUNCH_V4: &str = "5108f0792be055032e14cc6ffeb20217caf7496a55b1c342f6e191436a70fb34";
const LUNCH_V5: &str = "5fa47ca6519b1d5d3a8d68995a6ce9d57c4266a6a73602f9011c25f496352ae9";
pub(super) const LUNCH_V6: &str =
    "c23f12e001b0b8a9743d8468eb723bdf3dc80230e21698300ca6781131e0b195";
pub(super) const LUNCH_V7: &str =
    "8c5b57b720db87ea452c2f0d576be83f36fc65be3c27d30488f05637bd4cef58";
pub(super) const LUNCH_V8: &str =
    "f98f9246752684fbbe99a9fae820d98a55d8feeff486b82931a853f8fd0110ba";
pub(crate) fn retained_personal_rooms(program: &Program) -> bool {
    matches!(
        program.digest.as_str(),
        HOME_V2 | HOME_V3 | HOME_V4 | HOME_V5
    )
}

pub(super) fn retained_personal_destination(program: &Program) -> bool {
    program.legacy_room_authority
        && matches!(
            program.digest.as_str(),
            FABRICHAT_V2 | FABRICHAT_V3 | FABRICHAT_V4 | FABRICHAT_V5 | FABRICHAT_V6 | FABRICHAT_V8
        )
}

const HOME_V2: &str = "41c90a246f855427fc5db5ac34988238a00d8b04d49627e8bdd1c49b03976286";
const HOME_V3: &str = "1496a76ef4990ab3a490d4406a3761b14bdf2f3279aade925fcb7a6bb0064cf5";
pub(super) const HOME_V4: &str = "c424c0536711f5bc2a2281576fe64d5e8338793020a8508cc90f7679916f1992";

pub(super) const HOME_V5: &str = "3a9cb60c3cc56940e100cd7a8777e51a3ef40b664e36dac57f5ba03fd9e62e35";

const ONLINE_ROW_LIMIT: usize = 512;
const ONLINE_BYTES_LIMIT: usize = 4 * 1024 * 1024;
const ONLINE_FIELD_LIMIT: usize = 16;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct OnlineUpgrade {
    expected_digest: String,
    expected_lock_revision: u64,
    artifact: Artifact,
    #[serde(default)]
    defaults: Map<String, Value>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Lock {
    format: u32,
    lineage: String,
    revision: u64,
    relations: Vec<Relation>,
    declarations: Option<Vec<Declaration>>,
    #[serde(rename = "childSites")]
    child_sites: Option<Vec<ChildSite>>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Declaration {
    id: String,
    path: Vec<String>,
    #[serde(default)]
    retired: bool,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ChildSite {
    id: String,
    path: [String; 3],
    site: String,
    #[serde(default)]
    retired: bool,
    #[serde(default)]
    previous_paths: Vec<[String; 3]>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Relation {
    id: String,
    name: String,
    read: String,
    write: String,
    fields: Vec<Field>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Field {
    id: String,
    name: String,
    storage: String,
    #[serde(rename = "type")]
    kind: String,
    #[serde(default)]
    retired: bool,
    #[serde(default)]
    previous_names: Vec<String>,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub(crate) struct Artifact {
    pub(super) plan: Value,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    session_plan: Option<Value>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    session_inputs: Vec<String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    session_transfers: BTreeMap<String, session_state::Transfer>,
    collections: Value,
    pub(crate) field_lock: Value,
    pub(crate) source: Option<String>,
    pub(crate) display: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) observation: Option<super::scalar_observation::Declaration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) embedding: Option<super::embedding::Declaration>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) attachment_view: Option<Box<super::chat_files::Projection>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) room_admission: Option<super::room_access::Admission>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) room_directory: Option<Box<super::room_directory::Directory>>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(super) civil_calendar: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) boolean_undo: Option<Box<super::boolean_undo::Declaration>>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(super) collection_inputs: Box<super::collection_inputs::Inputs>,
}

struct Change {
    relation: String,
    old: BTreeMap<String, Field>,
    new: BTreeMap<String, Field>,
}

fn refused(reason: &'static str) -> Failure {
    Failure::new(409, reason)
}

fn valid_name(value: &str) -> bool {
    !value.is_empty() && !matches!(value, "$" | "$key" | "__proto__")
}

fn valid_id(value: &str) -> bool {
    value.len() == 64
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
}

fn declared_paths(
    plan: &Value,
    include_writes: bool,
) -> Result<BTreeMap<Vec<String>, Option<&str>>> {
    fn sites<'a>(
        steps: &'a [Value],
        verb: &str,
        paths: &mut BTreeMap<Vec<String>, Option<&'a str>>,
        include_writes: bool,
    ) -> Result<()> {
        for action in steps {
            let (kind, target, id) = match action["op"].as_str() {
                Some("put") if include_writes || action.get("allocationSite").is_some() => {
                    ("write", &action["table"], action["allocationSite"].as_str())
                }
                Some("schedule") => (
                    "effect",
                    &action["sink"],
                    Some(
                        action["site"]
                            .as_str()
                            .ok_or_else(|| refused("An effect has no site ID"))?,
                    ),
                ),
                Some("each" | "eachInput") => {
                    if let Some(steps) = action["steps"].as_array() {
                        sites(steps, verb, paths, include_writes)?;
                    }
                    continue;
                }
                Some("if") => {
                    for branch in ["then", "else"] {
                        if let Some(steps) = action[branch].as_array() {
                            sites(steps, verb, paths, include_writes)?;
                        }
                    }
                    continue;
                }
                _ => continue,
            };
            let target = target
                .as_str()
                .ok_or_else(|| refused("A site has no target"))?;
            let mut path = vec![kind.to_owned(), verb.to_owned(), target.to_owned()];
            if kind == "write"
                && let Some(site) = action["caseSite"].as_str()
            {
                path.push(site.to_owned());
            }
            if paths.insert(path, id).is_some() {
                return Err(refused("An event has indistinguishable sites"));
            }
        }
        Ok(())
    }

    let mut paths = BTreeMap::new();
    if include_writes && let Some(view) = plan["view"].as_object() {
        for name in view.keys() {
            paths.insert(vec!["output".to_owned(), name.clone()], None);
        }
    }
    for (verb, steps) in plan["events"]
        .as_object()
        .ok_or_else(|| refused("The lock has no event interface"))?
    {
        if include_writes {
            paths.insert(vec!["verb".to_owned(), verb.clone()], None);
        }
        sites(
            steps
                .as_array()
                .ok_or_else(|| refused("An event has no instruction list"))?,
            verb,
            &mut paths,
            include_writes,
        )?;
    }
    Ok(paths)
}

fn check_lock(source: &Value, plan: &Program) -> Result<Lock> {
    let lock: Lock = serde_json::from_value(source.clone())
        .map_err(|_| refused("The candidate has an invalid field lock"))?;
    if lock.format != 1
        || lock.revision == 0
        || lock.revision > i64::MAX as u64
        || !valid_name(&lock.lineage)
    {
        return Err(refused("Unsupported field-lock revision or format"));
    }
    let tables = plan.plan["tables"]
        .as_object()
        .ok_or_else(|| refused("The plan declares no relations"))?;
    if lock.relations.len() != tables.len() {
        return Err(refused("The field lock does not cover all relations"));
    }
    let mut ids = BTreeSet::new();
    let mut relations = BTreeSet::new();
    for relation in &lock.relations {
        let table = tables
            .get(&relation.name)
            .ok_or_else(|| refused("The field lock names an unknown relation"))?;
        if !valid_name(&relation.name)
            || !valid_id(&relation.id)
            || !ids.insert(&relation.id)
            || !relations.insert(&relation.name)
            || table["read"].as_str().unwrap_or("all") != relation.read
            || table["write"] != relation.write
        {
            return Err(refused(
                "The relation identity or access does not match the plan",
            ));
        }
        let mut storage = BTreeSet::new();
        let mut active = BTreeSet::new();
        let schema = table["fields"]
            .as_object()
            .ok_or_else(|| refused("The plan declares invalid fields"))?;
        for field in &relation.fields {
            if !valid_id(&field.id)
                || !ids.insert(&field.id)
                || !valid_name(&field.name)
                || !valid_name(&field.storage)
                || !storage.insert(&field.storage)
                || !matches!(field.kind.as_str(), "integer" | "boolean" | "string")
                || field.previous_names.iter().any(|name| !valid_name(name))
            {
                return Err(refused(
                    "The field lock reuses an identity or has an invalid field",
                ));
            }
            if !field.retired
                && (!active.insert(&field.name)
                    || schema.get(&field.storage) != Some(&json!(field.kind)))
            {
                return Err(refused("The active field identities do not match the plan"));
            }
        }
        if active.len() != schema.len() {
            return Err(refused("The field lock does not cover all active fields"));
        }
    }
    if let Some(sites) = &lock.child_sites {
        let mut paths = BTreeSet::new();
        let mut names = BTreeSet::new();
        for site in sites {
            if !valid_id(&site.id)
                || !ids.insert(&site.id)
                || !valid_name(&site.site)
                || site.path.iter().any(|part| !valid_name(part))
                || site
                    .previous_paths
                    .iter()
                    .flatten()
                    .any(|part| !valid_name(part))
                || !site.retired && (!paths.insert(&site.path) || !names.insert(&site.site))
            {
                return Err(refused("Invalid locked child application identity"));
            }
        }
    }
    let expected = declared_paths(&plan.plan, lock.declarations.is_some())?;
    if let Some(declarations) = &lock.declarations {
        let mut active = BTreeMap::new();
        for item in declarations {
            let path = item.path.as_slice();
            if !valid_id(&item.id)
                || !ids.insert(&item.id)
                || !path.iter().all(|part| valid_name(part))
                || !matches!(path, [kind, _] if kind == "output" || kind == "verb")
                    && !matches!(path, [kind, _, _] if kind == "write" || kind == "effect")
                    && !matches!(path, [kind, _, _, _] if kind == "write")
                || !item.retired && active.insert(item.path.clone(), item.id.as_str()).is_some()
            {
                return Err(refused("An export or write-site lock identity is invalid"));
            }
        }
        if active.keys().ne(expected.keys())
            || expected
                .iter()
                .any(|(path, site)| site.is_some_and(|id| active.get(path) != Some(&id)))
        {
            return Err(refused(
                "The locked exports and sites do not match the plan",
            ));
        }
    } else if !expected.is_empty() {
        return Err(refused("An effect plan requires locked site identities"));
    }
    Ok(lock)
}

impl Program {
    pub(crate) fn with_field_lock(mut self, source: &str) -> Result<Self> {
        let value: Value = serde_json::from_str(source)?;
        check_lock(&value, &self)?;
        self.field_lock = Some(value);
        Ok(self)
    }

    pub(crate) fn bind_display_floor(
        &mut self,
        lineage: &str,
        revision: std::num::NonZeroU64,
    ) -> Result<()> {
        let source = self
            .field_lock
            .as_ref()
            .ok_or_else(|| refused("A presentation floor requires a verified field lock"))?;
        if source["lineage"] != lineage {
            return Err(refused(
                "The presentation floor names a different field-lock lineage",
            ));
        }
        if i64::try_from(revision.get()).is_err() {
            return Err(refused(
                "The presentation floor exceeds the field-lock revision range",
            ));
        }
        self.minimum_display_revision = Some(revision);
        Ok(())
    }

    pub(crate) fn allows_current_stale_view(&self, digest: &str, revision: u64) -> bool {
        !self.private_space
            && self.predict
            && self.digest == digest
            && self.compiled.all_rows_visible()
            && self.display["template"].is_array()
            && self
                .field_lock
                .as_ref()
                .and_then(|lock| lock["revision"].as_u64())
                == Some(revision)
            && self.supports_display()
    }

    pub(crate) fn supports_display(&self) -> bool {
        self.minimum_display_revision.is_none_or(|floor| {
            self.field_lock
                .as_ref()
                .and_then(|lock| lock["revision"].as_u64())
                .is_some_and(|revision| revision >= floor.get())
        })
    }

    pub(super) fn checked_primitive_layouts(
        &self,
    ) -> Result<Vec<(String, super::locked_primitive::Layout)>> {
        use super::locked_primitive::{Field, Kind, Layout};

        if self.private_space {
            return Ok(Vec::new());
        }
        let Some(source) = &self.field_lock else {
            return Ok(Vec::new());
        };
        let lock = check_lock(source, self)?;
        let mut layouts = Vec::new();
        for relation in lock.relations {
            if relation.read != "all"
                || relation.name.contains('\0')
                || !self.layouts.is_empty()
                    && !self
                        .collection_inputs
                        .get(&relation.name)
                        .is_some_and(super::collection_inputs::Input::uses_typed)
            {
                continue;
            }
            let mut fields = Vec::new();
            for field in relation.fields.into_iter().filter(|field| !field.retired) {
                let kind = match field.kind.as_str() {
                    "integer" => Kind::Integer,
                    "boolean" => Kind::Boolean,
                    "string" => Kind::String,
                    _ => return Err(refused("Unknown checked field type")),
                };
                fields.push(Field {
                    id: field.id,
                    storage: field.storage,
                    kind,
                });
            }
            // The inspection projection supplies two JSON constructor arguments per column.
            if fields.is_empty()
                || fields.len() > 63
                || fields.iter().any(|field| field.storage.contains('\0'))
            {
                continue;
            }
            fields.sort_by(|left, right| left.id.cmp(&right.id));
            layouts.push((
                relation.name,
                Layout {
                    relation_id: relation.id,
                    fields,
                },
            ));
        }
        layouts.sort_by(|left, right| left.0.cmp(&right.0));
        Ok(layouts)
    }

    fn declared_mixed_layout(
        &self,
        declaration: &Value,
    ) -> Result<(String, super::mixed_rows::Layout)> {
        use super::{
            locked_primitive::Kind,
            mixed_rows::{Field, Layout},
        };
        #[derive(Deserialize)]
        #[serde(deny_unknown_fields)]
        struct Declaration {
            relation: String,
            columns: BTreeMap<String, String>,
        }
        let invalid =
            || refused("A mixed layout needs a complete field-locked public issuer relation");
        let spec: Declaration =
            serde_json::from_value(declaration.clone()).map_err(|_| invalid())?;
        let hold = self.field_lock.as_ref().ok_or_else(invalid)?;
        let lock = check_lock(hold, self)?;
        let relation = lock
            .relations
            .into_iter()
            .find(|item| item.name == spec.relation)
            .ok_or_else(invalid)?;
        if self.private_space || relation.read != "all" || relation.write != "issuer" {
            return Err(invalid());
        }
        let fields = relation
            .fields
            .into_iter()
            .filter(|field| !field.retired)
            .map(|field| {
                let column = spec.columns.get(&field.name).ok_or_else(invalid)?.clone();
                let kind = match field.kind.as_str() {
                    "string" => Kind::String,
                    "integer" => Kind::Integer,
                    "boolean" => Kind::Boolean,
                    _ => return Err(invalid()),
                };
                Ok(Field {
                    storage: field.storage,
                    column,
                    kind,
                })
            })
            .collect::<Result<Vec<_>>>()?;
        if fields.len() != spec.columns.len() {
            return Err(invalid());
        }
        Ok((spec.relation, Layout::checked(relation.id, fields)?))
    }

    pub(super) fn query_columns(
        &self,
        relation: &str,
    ) -> Result<Vec<super::query_binding::Column>> {
        let lock = self
            .field_lock
            .as_ref()
            .ok_or_else(|| refused("Query bindings require a field lock"))?;
        let row = check_lock(lock, self)?
            .relations
            .into_iter()
            .find(|item| item.name == relation)
            .ok_or_else(|| refused("Unknown query binding relation"))?;
        let mut columns: Vec<_> = row
            .fields
            .into_iter()
            .filter(|field| !field.retired)
            .map(|field| super::query_binding::Column {
                id: field.id,
                name: field.name,
                storage: field.storage,
                kind: field.kind,
                former: field.previous_names,
            })
            .collect();
        columns.sort_by(|left, right| left.id.cmp(&right.id));
        Ok(columns)
    }

    pub(super) fn checked_public_text_layout(
        &self,
        name: &str,
        message_key: &str,
    ) -> Result<Option<super::locked_text::Layout>> {
        let Some(source) = &self.field_lock else {
            return Ok(None);
        };
        let lock = check_lock(source, self)?;
        let Some(relation) = lock.relations.iter().find(|relation| relation.name == name) else {
            return Ok(None);
        };
        if relation.read != "all" || relation.write != "issuer" || self.private_space {
            return Ok(None);
        }
        let fields: Option<Vec<_>> = relation
            .fields
            .iter()
            .filter(|field| !field.retired)
            .map(|field| (field.kind == "string").then(|| field.storage.clone()))
            .collect();
        fields
            .map(|fields| {
                super::locked_text::Layout::checked(relation.id.clone(), fields, message_key)
            })
            .transpose()
    }
}

fn active(fields: &[Field]) -> BTreeMap<String, Field> {
    fields
        .iter()
        .filter(|field| !field.retired)
        .map(|field| (field.storage.clone(), field.clone()))
        .collect()
}

fn compare(previous: &Lock, next: &Lock) -> Result<Vec<Change>> {
    if previous.lineage != next.lineage
        || next.revision <= previous.revision
        || next.relations.len() < previous.relations.len()
    {
        return Err(refused(
            "The candidate lock does not extend the installed version",
        ));
    }
    if let Some(old) = &previous.declarations {
        let Some(new) = &next.declarations else {
            return Err(refused(
                "An upgrade cannot drop its export and write-site identities",
            ));
        };
        if old.iter().any(|item| !new.contains(item)) {
            return Err(refused(
                "An upgrade changes an existing export or write-site identity",
            ));
        }
    }
    if let Some(sites) = &previous.child_sites {
        let candidate = next.child_sites.as_deref().unwrap_or_default();
        for old in sites {
            let new = candidate
                .iter()
                .find(|site| site.id == old.id)
                .ok_or_else(|| refused("An upgrade removed a historical child identity"))?;
            if old.site != new.site
                || old.retired && !new.retired
                || !new.previous_paths.starts_with(&old.previous_paths)
                || old.path != new.path
                    && new.previous_paths.get(old.previous_paths.len()) != Some(&old.path)
            {
                return Err(refused(
                    "An upgrade changes a child identity or its history",
                ));
            }
        }
    }
    let mut result = Vec::new();
    for old in &previous.relations {
        let new = next
            .relations
            .iter()
            .find(|relation| relation.id == old.id)
            .ok_or_else(|| refused("A relation lost its existing identity"))?;
        if old.name != new.name || old.read != new.read || old.write != new.write {
            return Err(refused(
                "The upgrade changes a relation name or its authority",
            ));
        }
        for old_field in &old.fields {
            let new_field = new
                .fields
                .iter()
                .find(|field| field.id == old_field.id)
                .ok_or_else(|| refused("The candidate removed a historical field identity"))?;
            if old_field.storage != new_field.storage
                || old_field.kind != new_field.kind
                || (old_field.retired && !new_field.retired)
                || !new_field
                    .previous_names
                    .starts_with(&old_field.previous_names)
                || (old_field.name != new_field.name
                    && new_field.previous_names.get(old_field.previous_names.len())
                        != Some(&old_field.name))
            {
                return Err(refused(
                    "A field identity, type, history, or storage name changed",
                ));
            }
            if old_field.storage == "issuer"
                && (new_field.retired || new_field.name != old_field.name)
            {
                return Err(refused("The upgrade changes existing issuer attribution"));
            }
        }
        let old_fields = active(&old.fields);
        let new_fields = active(&new.fields);
        if old_fields.keys().ne(new_fields.keys()) {
            result.push(Change {
                relation: old.name.clone(),
                old: old_fields,
                new: new_fields,
            });
        }
    }
    Ok(result)
}

fn scalar(value: &Value, field: &Field) -> bool {
    match field.kind.as_str() {
        "integer" => value
            .as_i64()
            .is_some_and(|value| value.unsigned_abs() <= 9_007_199_254_740_991),
        "boolean" => value.is_boolean(),
        "string" => value.is_string(),
        _ => false,
    }
}

fn strip_changed_fields(
    value: &mut Value,
    changed: &BTreeMap<&str, BTreeMap<&str, &Field>>,
) -> Result<()> {
    if let Some(actions) = value.as_object_mut() {
        if actions.get("op") == Some(&json!("put"))
            && let Some(columns) = actions
                .get("table")
                .and_then(Value::as_str)
                .and_then(|table| changed.get(table))
            && let Some(fields) = actions.get_mut("fields").and_then(Value::as_object_mut)
        {
            for (name, field) in columns {
                if let Some(value) = fields.remove(*name)
                    && !scalar(&value, field)
                {
                    return Err(refused(
                        "The upgrade changes a handler's argument or computation",
                    ));
                }
            }
        }
        for item in actions.values_mut() {
            strip_changed_fields(item, changed)?;
        }
    } else if let Some(items) = value.as_array_mut() {
        for item in items {
            strip_changed_fields(item, changed)?;
        }
    }
    Ok(())
}

fn check_row_shape_dependencies(
    value: &Value,
    changes: &[Change],
    counts_rows: bool,
) -> Result<()> {
    match value {
        Value::Object(nodes) => {
            let operation = nodes.get("$").and_then(Value::as_str);
            if operation == Some("rows")
                && !counts_rows
                && !nodes.get("project").is_some_and(Value::is_array)
                && changes.iter().any(|change| {
                    nodes.get("table").and_then(Value::as_str) == Some(&change.relation)
                })
            {
                return Err(refused(
                    "An unprojected row would change shape under the upgrade",
                ));
            }
            for (key, child) in nodes {
                check_row_shape_dependencies(
                    child,
                    changes,
                    operation == Some("count") && key == "rows",
                )?;
            }
        }
        Value::Array(nodes) => {
            for node in nodes {
                check_row_shape_dependencies(node, changes, false)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn owned_delete_only(event: &Value, plan: &Value) -> bool {
    let Some([instruction]) = event.as_array().map(Vec::as_slice) else {
        return false;
    };
    if instruction["op"] != "delete" || instruction.get("when").is_some() {
        return false;
    }
    let Some(table) = instruction["table"].as_str() else {
        return false;
    };
    let key = &instruction["key"];
    let actor = |value: &Value| value == &json!({"$":"actor"});
    match plan["tables"][table]["write"].as_str() {
        Some("self") => actor(key),
        Some("issuer") if key["$"] == "key" => {
            matches!(key["parts"].as_array().map(Vec::as_slice), Some([principal, suffix])
                if actor(principal) && suffix["$"] == "arg" && suffix["name"].is_string())
        }
        _ => false,
    }
}

fn owned_append_to_new_relation<'a>(event: &'a Value, plan: &Value) -> Option<&'a str> {
    fn admitted_value(value: &Value) -> bool {
        match value["$"].as_str() {
            Some("arg") => value["name"].as_str().is_some(),
            Some("time") => true,
            Some("trim") => admitted_value(&value["value"]),
            _ => value.is_string() || value.is_number() || value.is_boolean(),
        }
    }
    let (put, guards) = event.as_array()?.split_last()?;
    if put["op"] != "put"
        || put.get("when").is_some()
        || guards.iter().any(|guard| guard["op"] != "require")
        || put["key"] != json!({"$":"key","parts":[{"$":"actor"},{"$":"eventId"}]})
    {
        return None;
    }
    let name = put["table"].as_str()?;
    let table = &plan["tables"][name];
    let fields = put["fields"].as_object()?;
    let schema = table["fields"].as_object()?;
    (table["write"] == "issuer"
        && table["read"] == "all"
        && fields.len() + 1 == schema.len()
        && fields.iter().all(|(name, value)| {
            name != "issuer" && schema.contains_key(name) && admitted_value(value)
        }))
    .then_some(name)
}

pub(super) const FABRICHAT_V20: &str =
    "5d552901c4704eee54e5106ea9d178c76da92a5ea517a9c43b2263c9ded6d35f";

const FABRICHAT_V2: &str = "163d94bf4ae9d61ab21ec49c7e66fb6df06bc341b13f0017aa7f501eebf1010b";
pub(super) const FABRICHAT_V3: &str =
    "83db01490072af8b2bfac683308ea51de1fa7e63da86326bae0a3a05dc66658e";
pub(super) const FABRICHAT_V4: &str =
    "c6be7683b2c2fff66f1e114fb851881102ef0d33c5b74a6d2e2eaa178907308d";

pub(super) const FABRICHAT_V5: &str =
    "a6f9f04df9a9457ad9f253eca2a8dafbbb9d5a8acd58406268bf1ae57140906f";

pub(super) const FABRICHAT_V6: &str =
    "d6d4ee3aded8a950edce0a8f3a5dd1f62fc7e60977d9b7ad4a02328430b6c76e";

pub(super) const FABRICHAT_V8: &str =
    "945b8645da7940fcb67f628adac37cc7217316186d80cbeeecf675486ad6c47d";

fn normalize_original_message_body(old: &Program, new: &Program, events: &mut Value) -> Result<()> {
    if old.digest != FABRICHAT_V2 || new.digest != FABRICHAT_V3 {
        return Ok(());
    }
    // Compare the reviewed presentation of message content with the parent
    // executable after restoring the sole difference in both append verbs.
    for verb in ["send", "reply"] {
        let body = events[verb]
            .as_array_mut()
            .and_then(|steps| steps.last_mut())
            .and_then(|append| append["fields"].as_object_mut())
            .and_then(|fields| fields.get_mut("text"))
            .ok_or_else(|| refused("The message body assignment is unavailable"))?;
        *body = json!({"$":"trim","value":body});
    }
    Ok(())
}

fn normalize_option_membership(expression: &mut Value) {
    match expression {
        Value::Object(fields) => {
            if fields.get("$") == Some(&json!("rows"))
                && fields.get("table") == Some(&json!("votes"))
                && fields.get("requireKey") == Some(&json!({"table":"options","field":"optionId"}))
            {
                fields.remove("requireKey");
            }
            fields.values_mut().for_each(normalize_option_membership);
        }
        Value::Array(items) => items.iter_mut().for_each(normalize_option_membership),
        _ => {}
    }
}

fn check_interfaces(old: &Program, new: &Program, changes: &[Change]) -> Result<Vec<String>> {
    let option_removal = old.digest == LUNCH_V4 && new.digest == LUNCH_V5;
    let chat_placement_revision = old.digest == FABRICHAT_V6 && new.digest == FABRICHAT_V8;
    let composer_draft = old.digest == FABRICHAT_V8 && new.digest == FABRICHAT_V20;
    let mut new_view = new.plan["view"].clone();
    if composer_draft && let Some(view) = new_view.as_object_mut() {
        view.remove("composerText");
        view.remove("composerRevision");
    }
    if chat_placement_revision && let Some(view) = new_view.as_object_mut() {
        view.remove("mainReplies");
        view.remove("replyPlacement");
    }
    if option_removal {
        normalize_option_membership(&mut new_view);
    }
    if old.plan["view"] != new_view
        || old.predict != new.predict
        || old.private_space != new.private_space
        || old.layout_source != new.layout_source
    {
        return Err(refused(
            "The upgrade changes a view, authority, or collection layout",
        ));
    }
    let from: BTreeMap<_, _> = changes
        .iter()
        .map(|change| {
            (
                change.relation.as_str(),
                change
                    .old
                    .iter()
                    .filter(|(field, _)| !change.new.contains_key(*field))
                    .map(|(name, field)| (name.as_str(), field))
                    .collect(),
            )
        })
        .collect();
    let to: BTreeMap<_, _> = changes
        .iter()
        .map(|change| {
            (
                change.relation.as_str(),
                change
                    .new
                    .iter()
                    .filter(|(field, _)| !change.old.contains_key(*field))
                    .map(|(name, field)| (name.as_str(), field))
                    .collect(),
            )
        })
        .collect();
    if !changes.is_empty() {
        for program in [old, new] {
            for field in ["view", "events"] {
                check_row_shape_dependencies(&program.plan[field], changes, false)?;
            }
        }
    }
    let mut old_events = old.plan["events"].clone();
    let mut new_events = new.plan["events"].clone();
    normalize_original_message_body(old, new, &mut new_events)?;
    strip_changed_fields(&mut old_events, &from)?;
    strip_changed_fields(&mut new_events, &to)?;
    let old_events = old_events
        .as_object()
        .ok_or_else(|| refused("The installed event interface is invalid"))?;
    let new_events = new_events
        .as_object()
        .ok_or_else(|| refused("The candidate event interface is invalid"))?;
    if old_events
        .iter()
        .any(|(name, event)| new_events.get(name) != Some(event))
    {
        return Err(refused(
            "The upgrade changes an exported event or allocation site",
        ));
    }
    let old_tables = old.plan["tables"]
        .as_object()
        .ok_or_else(|| refused("The installed relations are invalid"))?;
    let new_tables = new.plan["tables"]
        .as_object()
        .ok_or_else(|| refused("The candidate relations are invalid"))?;
    let mut unbound: BTreeSet<_> = new_tables
        .keys()
        .filter(|name| !old_tables.contains_key(*name))
        .map(String::as_str)
        .collect();
    let chat_attachment_revision = old.digest == FABRICHAT_V5 && new.digest == FABRICHAT_V6;
    let topic_edit_revision = old.digest == super::topics_activity::TOPICS_V4
        && new.digest == super::topics_activity::TOPICS_V5;
    let topic_comment_revision = old.digest == super::topics_activity::TOPICS_V3
        && new.digest == super::topics_activity::TOPICS_V4;
    if chat_placement_revision {
        unbound.remove("mainReplies");
        unbound.remove("replyPlacement");
    }
    if composer_draft {
        unbound.remove("composerDraft");
        for (old_verb, new_verb) in [
            ("send", "sendComposer"),
            ("sendAttached", "sendComposerAttached"),
        ] {
            let steps = new_events[new_verb]
                .as_array()
                .ok_or_else(|| refused("Missing draft composer"))?;
            let (_, core) = super::chat_files::without_owned_draft(new, steps)
                .ok_or_else(|| refused("Invalid owned draft composer"))?;
            if old_events[old_verb] != Value::Array(core) {
                return Err(refused(
                    "The draft composer changes the existing message operation",
                ));
            }
        }
    }
    if topic_comment_revision {
        unbound.remove("commentChanges");
    }
    let mut added = Vec::new();
    for (name, event) in new_events {
        if !old_events.contains_key(name) {
            let home_rename =
                old.digest == HOME_V2 && new.digest == HOME_V3 && name == "renameRoom";
            // The approved pair adds two guarded verbs writing one empty issuer relation.
            let topic_comment =
                topic_comment_revision && matches!(name.as_str(), "editComment" | "retractComment");
            let reviewed = composer_draft
                && matches!(
                    name.as_str(),
                    "keepComposer" | "sendComposer" | "sendComposerAttached"
                )
                || (topic_edit_revision
                    && matches!(name.as_str(), "renameTopic" | "editTopicBody"))
                || chat_attachment_revision
                    && matches!(name.as_str(), "sendAttached" | "replyAttached")
                || chat_placement_revision
                    && matches!(
                        name.as_str(),
                        "postReply" | "postReplyAttached" | "setReplyPlacement"
                    )
                || home_rename
                || topic_comment
                || option_removal && name == "removeOption"
                || event.as_array().is_some_and(Vec::is_empty)
                    && new.dialogs.values().any(|dialog| &dialog.clear == name)
                || owned_delete_only(event, &new.plan)
                || owned_append_to_new_relation(event, &new.plan)
                    .is_some_and(|relation| unbound.remove(relation));
            if !changes.is_empty() || !reviewed {
                return Err(refused(
                    "An added event must only delete one actor-owned row, append to a new issuer relation, or clear its caller's dialog",
                ));
            }
            added.push(name.clone());
        }
    }
    if !unbound.is_empty() {
        return Err(refused(
            "An added relation must be empty and have its own issuer append event",
        ));
    }
    if old.plan["initial"] != new.plan["initial"] {
        return Err(refused("The upgrade changes a fixture seed"));
    }
    Ok(added)
}

pub(super) fn install(db: &Connection) -> Result<()> {
    db.execute_batch(
        "CREATE TABLE IF NOT EXISTS crr_batch_plan (
           sequence INTEGER PRIMARY KEY REFERENCES event_batches(sequence) ON DELETE CASCADE,
           digest TEXT NOT NULL, lock_revision INTEGER
         ) STRICT;
         CREATE TABLE IF NOT EXISTS crr_plan_versions (
           workload TEXT NOT NULL, revision INTEGER NOT NULL, digest TEXT NOT NULL,
           artifact TEXT NOT NULL, PRIMARY KEY(workload, revision)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_plan_cutovers (
           workload TEXT NOT NULL, revision INTEGER NOT NULL, through_batch INTEGER NOT NULL,
           prior_digest TEXT NOT NULL, report TEXT NOT NULL, PRIMARY KEY(workload, revision),
           FOREIGN KEY(workload, revision) REFERENCES crr_plan_versions(workload, revision)
         ) STRICT, WITHOUT ROWID;
         CREATE TABLE IF NOT EXISTS crr_retired_columns (
           workload TEXT NOT NULL, revision INTEGER NOT NULL, scope TEXT NOT NULL,
           relation TEXT NOT NULL, row_key TEXT NOT NULL, issuer TEXT, values_json TEXT NOT NULL,
           PRIMARY KEY(workload, revision, scope, relation, row_key),
           FOREIGN KEY(workload, revision) REFERENCES crr_plan_versions(workload, revision)
         ) STRICT, WITHOUT ROWID;",
    )?;
    Ok(())
}

fn check_child_sites(lock: &Lock, program: &Program) -> Result<()> {
    let candidates = lock.child_sites.as_deref().unwrap_or_default();
    let active = candidates.iter().filter(|item| !item.retired);
    if lock.child_sites.is_none() {
        if program
            .child_bindings
            .values()
            .all(|binding| binding.site_path.is_none())
        {
            return Ok(());
        }
    } else {
        let mut by_path: BTreeMap<_, _> = active.map(|site| (&site.path, site)).collect();
        if crate::template::child_occurrences(&program.child_bindings).all(|binding| {
            binding
                .site_path
                .as_ref()
                .and_then(|path| by_path.remove(path))
                .is_some_and(|site| {
                    binding.site == site.site
                        && crate::template::child_site_id(&site.id) == Some(binding.site_id)
                })
        }) && by_path.is_empty()
        {
            return Ok(());
        }
    }
    Err(refused(
        "The locked child applications do not match the verified template",
    ))
}

impl Artifact {
    pub(crate) fn verified_program(&self, private_space: bool, predict: bool) -> Result<Program> {
        self.verified_presentation(private_space, predict, None)
    }

    pub(crate) fn verified_presentation(
        &self,
        private_space: bool,
        predict: bool,
        trusted: Option<&str>,
    ) -> Result<Program> {
        if let Some(session) = &self.session_plan {
            if self
                .display
                .as_ref()
                .is_some_and(|display| display.get("webLinkInput").is_some())
            {
                return Err(refused(
                    "Checked web link inputs require an ordinary durable plan",
                ));
            }
            return self.verified_session(session, private_space);
        }
        if !self.session_inputs.is_empty() || !self.session_transfers.is_empty() {
            return Err(refused("A tab-local input needs a verified client plan"));
        }
        let mut program = Program::load(self.plan.clone(), private_space, predict)
            .and_then(|program| program.with_collection_layouts(&self.collections.to_string()))
            .map_err(|_| refused("The candidate plan or collection layout failed verification"))?
            .with_field_lock(&self.field_lock.to_string())?;
        if let Some(observation) = &self.observation {
            if self.attachment_view.is_some()
                || self.display.as_ref().is_some_and(|display| {
                    [
                        "publicRecordLookup",
                        "publicItemArchive",
                        "publicSearchLookup",
                        "publicReferenceLookup",
                    ]
                    .iter()
                    .any(|key| display.get(key).is_some())
                })
            {
                return Err(refused(
                    "Public lookups and attachments are unavailable for scalar observation artifacts",
                ));
            }
            // A client pin covers all executable bytes, including the scalar entry.
            program.plan["observation"] = serde_json::to_value(observation)?;
            program.digest = super::hash(program.plan.to_string().as_bytes());
        }
        program.trusted_presentation = trusted.map(str::to_owned);
        if let Some(display) = &self.display {
            if display.get("webLinkInput").is_some() {
                program.web_link_input =
                    Some(super::web_link_input::Binding::verify(display, &program)?);
            }
            super::source_debug::verify(&program, self.source.as_deref(), display)?;
            program.child_bindings =
                crate::template::check_display(display, &program.plan, trusted)?;
            if let Some(relation) = crate::template::related_collection(display)? {
                if program.private_space
                    || self.observation.is_some()
                    || !program.layouts.contains_key(relation)
                {
                    return Err(refused(
                        "Related selection requires a checked indexed collection",
                    ));
                }
                program.related_collection = Some(relation.to_owned());
            }
            if let Some(query) = display.get("queryBinding") {
                if self.observation.is_some() || self.embedding.is_some() {
                    return Err(refused("Query bindings require a plain installed pattern"));
                }
                program.query_binding =
                    Some(Box::new(super::query_binding::verify(&program, query)?));
            }
            program.dialogs = super::dialog::bindings(display, &program.plan);
            if let Some(layout) = display.get("mixedIssuerStorage") {
                program.mixed_layout = Some(program.declared_mixed_layout(layout)?);
            }
            if let Some(index) = display.get("publicTextIndex") {
                #[derive(Deserialize)]
                #[serde(rename_all = "camelCase", deny_unknown_fields)]
                struct Declaration {
                    relation: String,
                    reference_field: String,
                }
                let declaration: Declaration = serde_json::from_value(index.clone())
                    .map_err(|_| refused("Invalid public text index declaration"))?;
                let layout = program
                    .checked_public_text_layout(
                        &declaration.relation,
                        &declaration.reference_field,
                    )?
                    .ok_or_else(|| {
                        refused("A public text index needs field-locked public issuer text rows")
                    })?;
                program.text_layout = Some((declaration.relation, layout));
            }
            if let Some(lookup) = display.get("publicSearchLookup") {
                program.public_search = Some(Box::new(super::public_search::Binding::verify(
                    lookup, &program,
                )?));
            }
            if let Some(window) = display.get("publicActivityWindow") {
                program.activity_window = Some(super::activity_rank::Window::verify(
                    window, &program, trusted,
                )?);
            }
            if let Some(lookup) = display.get("publicRecordLookup") {
                program.public_record =
                    Some(super::public_record::Lookup::verify(lookup, &program)?);
            }
            if let Some(item) = display.get("publicItemRoute") {
                let lookup = program.public_record.as_ref().ok_or_else(|| {
                    refused("An item route requires a checked public record lookup")
                })?;
                program.item_key = Some(super::ItemKey::verify(item, lookup)?);
            }
            if let Some(archive) = display.get("publicItemArchive") {
                let lookup = program
                    .public_record
                    .as_ref()
                    .filter(|_| program.item_key.is_some())
                    .ok_or_else(|| {
                        refused("An item archive requires a checked public item route")
                    })?;
                program.item_archive = Some(super::item_archive::Projection::verify(
                    archive, lookup, &program,
                )?);
            }
            if let Some(window) = display.get("publicItemChildWindow") {
                program.public_item_window = Some(Box::new(
                    super::public_item_window::Window::verify(window, &program)?,
                ));
            }
            if let Some(output) = program
                .public_record
                .as_ref()
                .and_then(super::public_record::Lookup::activity_projection)
                && (program
                    .item_archive
                    .as_ref()
                    .is_some_and(|archive| archive.outputs(output))
                    || program
                        .public_item_window
                        .as_ref()
                        .is_some_and(|window| window.supplies(output)))
            {
                return Err(refused(
                    "The activity detail collides with an item projection",
                ));
            }
            if let Some(window) = display.get("publicItemEditedWindow") {
                program.public_edited_window = Some(Box::new(
                    super::public_edited_window::Window::verify(window, &program)?,
                ));
            }
            if let Some(binding) = display.get("publicItemProseReferences") {
                program.public_prose_references = Some(Box::new(
                    super::public_prose_references::Binding::verify(binding, display, &program)?,
                ));
            }
            if let Some(lookup) = display.get("publicReferenceLookup") {
                program.reference_lookup =
                    Some(super::reference_lookup::Lookup::verify(lookup, &program)?);
            }
            if super::child_viewers::enabled(&program)
                && (program.private_space
                    || program.predict
                    || program.compiled.direct_nearest().is_some())
            {
                return Err(refused("Viewer-owned children require a shared local view"));
            }
        }
        if trusted == Some("topics") {
            super::topics_search::bind_retained_reference_lookup(&mut program)?;
        }
        let lock = check_lock(&self.field_lock, &program)?;
        check_child_sites(&lock, &program)?;
        program.source = self.source.as_deref().map(Into::into);
        program.display = self.display.clone().unwrap_or_default().into();
        program.observation = self
            .observation
            .as_ref()
            .map(|declaration| declaration.verify(&program).map(std::sync::Arc::new))
            .transpose()?;
        if self.civil_calendar {
            program.bind_civil_calendar()?;
        }
        if let Some(binding) = &self.embedding {
            if program.observation.is_some() {
                return Err(refused("An embedding needs a public event-owned plan"));
            }
            binding.verify(&program)?;
            program.plan["embedding"] = serde_json::to_value(binding)?;
            program.digest = super::hash(program.plan.to_string().as_bytes());
            program.embedding = Some(binding.clone());
        }
        if let Some(binding) = &self.boolean_undo {
            binding.verify(&program)?;
            program.boolean_undo = Some(binding.clone());
        }
        super::collection_inputs::verify(&program, &self.collection_inputs)?;
        program
            .collection_inputs
            .clone_from(&self.collection_inputs);
        program.legacy_attachment_authority = trusted == Some("fabrichat");
        if let Some(attachment) = &self.attachment_view {
            attachment.verify(&program)?;
            program.attachment_view = Some(attachment.clone());
        }
        program.legacy_room_authority = trusted == Some("fabrichat");
        program.room_admission = self.room_admission.or(program
            .legacy_room_authority
            .then_some(super::room_access::Admission::OwnerSelectedRoster));
        if let Some(admission) = program.room_admission {
            admission.verify(&program)?;
        }
        if let Some(directory) = &self.room_directory {
            directory.verify(&program)?;
            program.room_directory = Some(directory.clone());
            program.retained_room_directory = trusted == Some("home")
                && program.digest == HOME_V5
                && directory.is_retained_home_binding()
                && self.field_lock["revision"]
                    .as_u64()
                    .is_some_and(|revision| revision >= 8);
        }
        Ok(program)
    }

    fn verified_session(&self, session: &Value, private_space: bool) -> Result<Program> {
        let invalid = || refused("Install a plain tab-local scalar plan");
        let mixed = !self.session_inputs.is_empty();
        if (mixed && private_space)
            || self.collections != serde_json::json!({})
            || self.observation.is_some()
            || self.embedding.is_some()
            || self.attachment_view.is_some()
            || self.room_admission.is_some()
            || self.room_directory.is_some()
            || self.civil_calendar
            || self.boolean_undo.is_some()
            || !self.collection_inputs.is_empty()
        {
            return Err(invalid());
        }
        let combined = session_state::verify_plan(
            session,
            &self.plan,
            &self.session_inputs,
            &self.session_transfers,
        )?;
        let visible = Program::load(combined.clone(), false, false).map_err(|_| invalid())?;
        let lock = check_lock(&self.field_lock, &visible)?;
        check_child_sites(&lock, &visible)?;
        let display = self.display.as_ref().ok_or_else(invalid)?;
        session_state::verify_display(display, &session["events"], mixed, &self.session_transfers)?;
        super::source_debug::verify(&visible, self.source.as_deref(), display)?;
        if !crate::template::check_display(display, &combined, None)?.is_empty() {
            return Err(invalid());
        }
        let client = Program::load(session.clone(), false, false).map_err(|_| invalid())?;
        let host_plan = if mixed {
            self.plan.clone()
        } else {
            serde_json::json!({"tables":{},"events":{},"view":{"sessionDigest":client.digest}})
        };
        let mut host = Program::load(host_plan, private_space, false).map_err(|_| invalid())?;
        if mixed {
            host.digest = super::hash(
                serde_json::json!({"host": &host.plan, "session": &visible.digest})
                    .to_string()
                    .as_bytes(),
            );
        }
        host.source = self.source.as_deref().map(Into::into);
        host.display = display.clone().into();
        host.session_plan = Some(
            super::SessionPlan {
                source: session.clone(),
                compiled: client.compiled,
            }
            .into(),
        );
        host.session_inputs.clone_from(&self.session_inputs);
        host.session_transfers.clone_from(&self.session_transfers);
        Ok(host)
    }

    fn program(&self, installed: &Program) -> Result<Program> {
        if installed.session_plan.is_some() || self.session_plan.is_some() {
            return Err(refused("A tab-local plan requires a separate installation"));
        }
        if installed.embedding.is_some() || self.embedding.is_some() {
            return Err(refused(
                "An embedding binding requires a separate installation",
            ));
        }
        if installed.observation.is_some() || self.observation.is_some() {
            return Err(refused(
                "Scalar observation bindings require a separate installation",
            ));
        }
        if installed.display.get("queryBinding")
            != self
                .display
                .as_ref()
                .and_then(|display| display.get("queryBinding"))
        {
            return Err(refused(
                "Changing a query binding declaration requires a separate installation",
            ));
        }
        let digest = super::hash(self.plan.to_string().as_bytes());
        let known = if digest == installed.digest {
            Some(installed)
        } else {
            installed
                .predecessors
                .get(&digest)
                .map(|prior| &prior.program)
        };
        let adopted = known.and_then(|prior| {
            let needs_inputs =
                self.collection_inputs.is_empty() && !prior.collection_inputs.is_empty();
            let needs_attachment = prior.attachment_view.as_deref().is_some_and(|target| {
                self.attachment_view.as_deref().is_none_or(|current| {
                    prior.legacy_attachment_authority && current.can_adopt_composer(target)
                })
            });
            let needs_directory = self.room_directory.is_none() && prior.room_directory.is_some();
            if !needs_inputs && !needs_attachment && !needs_directory {
                return None;
            }
            let mut artifact = self.clone();
            if needs_inputs {
                artifact
                    .collection_inputs
                    .as_mut()
                    .clone_from(&prior.collection_inputs);
            }
            if needs_attachment {
                artifact.attachment_view.clone_from(&prior.attachment_view);
            }
            if needs_directory {
                artifact.room_directory.clone_from(&prior.room_directory);
            }
            Some(artifact)
        });
        let mut candidate = adopted.as_ref().unwrap_or(self).verified_presentation(
            installed.private_space,
            installed.predict,
            installed.trusted_presentation.as_deref(),
        )?;
        if installed.topics_item_discussion
            && (candidate.digest == installed.digest
                || (installed.digest.as_str(), candidate.digest.as_str())
                    == (
                        super::topics_activity::TOPICS_V6,
                        super::topics_activity::TOPICS_V7,
                    ))
            && candidate
                .item_archive
                .as_ref()
                .zip(installed.item_archive.as_ref())
                .is_some_and(|(candidate, installed)| candidate.same_detail(installed))
            && candidate
                .public_record
                .as_ref()
                .zip(installed.public_record.as_ref())
                .is_some_and(|(candidate, installed)| candidate.same_fields(installed))
            && candidate.item_key.map(super::ItemKey::name)
                == installed.item_key.map(super::ItemKey::name)
        {
            candidate.bind_item_detail_addon("topics-discussion-v1")?;
        }
        if !candidate.civil_calendar
            && (installed.retains_civil_calendar(&candidate.digest)
                || installed.civil_calendar && candidate.compiled.view_inputs().time_bucket)
        {
            candidate.bind_civil_calendar()?;
        }
        if installed.legacy_undo {
            if installed.inferred_boolean_undo
                && candidate.digest == installed.digest
                && candidate.boolean_undo.is_none()
            {
                candidate.inferred_boolean_undo = true;
                candidate.boolean_undo = installed.boolean_undo.clone();
            }
            candidate.legacy_undo = true;
        }
        if installed.boolean_undo != candidate.boolean_undo
            && !(installed.inferred_boolean_undo && candidate.boolean_undo.is_none())
        {
            return Err(refused("The upgrade changes the declared boolean inverse"));
        }
        if installed.digest == candidate.digest
            && installed.collection_inputs != candidate.collection_inputs
        {
            return Err(refused(
                "The upgrade changes collection inputs for an existing plan",
            ));
        }
        if installed.digest == candidate.digest
            && installed.attachment_view != candidate.attachment_view
        {
            return Err(refused(
                "The upgrade changes the attachment projection for an existing plan",
            ));
        }
        candidate.legacy_attachment_authority |= installed.legacy_attachment_authority;
        if installed.legacy_room_authority {
            candidate.legacy_room_authority = true;
            let admission = super::room_access::Admission::OwnerSelectedRoster;
            admission.verify(&candidate)?;
            candidate.room_admission = Some(admission);
        }
        // Retained Home plans predating the room directory can be reopened.
        // The durable binding still prevents removal once the store has pinned it.
        let retained_predecessor_without_directory = installed.retained_room_directory
            && known.is_some_and(|prior| {
                prior.digest != installed.digest && prior.room_directory.is_none()
            })
            && candidate.room_directory.is_none();
        if let Some(directory) = &installed.room_directory
            && candidate.room_directory.as_deref() != Some(directory)
            && !retained_predecessor_without_directory
        {
            return Err(refused("The upgrade changes the checked room directory"));
        }
        let directory_revision = self.field_lock["revision"].as_u64();
        candidate.retained_room_directory = installed.retained_room_directory
            && candidate.digest == HOME_V5
            && candidate
                .room_directory
                .as_ref()
                .is_some_and(|directory| directory.is_retained_home_binding())
            && directory_revision.is_some_and(|revision| revision >= 8);
        if installed.retained_room_directory
            && candidate.digest == HOME_V5
            && directory_revision.is_some_and(|revision| revision < 8)
        {
            candidate.room_directory = None;
        }
        if let Some(source) = &installed.personal_room_source {
            source.verify(&candidate)?;
            candidate.personal_room_source = Some(source.clone());
            candidate.retained_personal_room_source =
                installed.retained_personal_room_source && retained_personal_rooms(&candidate);
        }
        if candidate.child_bindings.len() != installed.child_bindings.len()
            || candidate.child_bindings.iter().any(|(verb, binding)| {
                installed
                    .child_bindings
                    .get(verb)
                    .is_none_or(|prior| !binding.same_owner_binding(prior))
            })
        {
            return Err(refused("The upgrade changes a child owner binding"));
        }
        if installed.reference_lookup.is_some() {
            super::topics_search::bind_retained_reference_lookup(&mut candidate)?;
        }
        candidate.minimum_display_revision = installed.minimum_display_revision;
        candidate
            .presentation_style
            .clone_from(&installed.presentation_style);
        Ok(candidate)
    }
}

impl Program {
    fn bind_civil_calendar(&mut self) -> Result<()> {
        if !self.compiled.view_inputs().time_bucket
            || self.plan["view"]
                .as_object()
                .is_none_or(|view| view.contains_key("period"))
            || self.compiled.kept_flat_map().is_some()
            || self.compiled.direct_nearest().is_some()
            || self.observation.is_some()
            || super::civil_calendar::uses_instant(&self.plan["events"])
        {
            return Err(refused(
                "A civil calendar needs an authored day projection and an available period field",
            ));
        }
        self.civil_calendar = true;
        Ok(())
    }

    fn retains_civil_calendar(&self, digest: &str) -> bool {
        self.digest == digest && self.civil_calendar
            || self
                .predecessors
                .get(digest)
                .is_some_and(|prior| prior.program.civil_calendar)
    }

    pub(crate) fn retained_bootstrap(&self, digest: &str) -> Result<Program> {
        let retained = self
            .predecessors
            .get(digest)
            .map(|prior| &prior.program)
            .filter(|prior| {
                !prior.private_space
                    && prior.compiled.all_rows_visible()
                    && !prior.has_query_input()
            })
            .ok_or_else(|| refused("Bootstrap requires a retained standalone public workload"))?;
        Ok(retained.clone())
    }

    pub(crate) fn packaged_upgrade(&self, from: &str) -> Result<Artifact> {
        let next = self
            .predecessors
            .get(from)
            .and_then(|prior| prior.successor.as_ref());
        let target = match next {
            Some(digest) => {
                &self
                    .predecessors
                    .get(digest)
                    .ok_or_else(|| refused("Missing retained successor"))?
                    .program
            }
            None => self,
        };
        Ok(serde_json::from_str(&serialized(target)?)?)
    }

    pub(crate) fn add_predecessor(
        &mut self,
        digest: &str,
        successor: Option<String>,
        mut prior: Program,
    ) -> Result<()> {
        if digest != prior.digest || prior.digest == self.digest {
            return Err(refused(
                "A retained plan does not match its predecessor digest",
            ));
        }
        if self.predecessors.contains_key(digest) {
            return Err(refused("Duplicate retained predecessor digest"));
        }
        if self.topics_item_discussion
            && prior
                .public_record
                .as_ref()
                .zip(self.public_record.as_ref())
                .is_some_and(|(prior, current)| prior.same_fields(current))
            && prior.item_key.map(super::ItemKey::name) == self.item_key.map(super::ItemKey::name)
            && prior
                .item_archive
                .as_ref()
                .zip(self.item_archive.as_ref())
                .is_some_and(|(prior, current)| prior.same_detail(current))
        {
            prior.bind_item_detail_addon("topics-discussion-v1")?;
        }
        let lock = |program: &Program| {
            check_lock(
                program
                    .field_lock
                    .as_ref()
                    .ok_or_else(|| refused("A retained version has no field lock"))?,
                program,
            )
        };
        let old = lock(&prior)?;
        let check =
            |target: &Program| classify_upgrade(&prior, target, &old, &lock(target)?).map(|_| ());
        let successor = match successor {
            Some(next) if next != self.digest => {
                let target = self
                    .predecessors
                    .get(&next)
                    .ok_or_else(|| refused("Register the retained intermediate plan first"))?;
                check(&target.program)?;
                Some(next)
            }
            Some(_) => {
                check(self)?;
                None
            }
            None => match check(self) {
                Ok(()) => None,
                // Older catalogs recorded both direct and multi-step upgrades
                // without successor pins. Preserve a unique validated path.
                Err(direct) => {
                    let mut candidates = self
                        .predecessors
                        .iter()
                        .filter(|(_, target)| check(&target.program).is_ok());
                    let Some((next, _)) = candidates.next() else {
                        return Err(direct);
                    };
                    if candidates.next().is_some() {
                        return Err(refused(
                            "Declare the successor for an ambiguous retained upgrade",
                        ));
                    }
                    Some(next.clone())
                }
            },
        };
        self.predecessors.insert(
            digest.to_owned(),
            RetainedProgram {
                program: prior,
                successor,
            },
        );
        Ok(())
    }
}

#[derive(Clone)]
pub(super) struct RetainedProgram {
    program: Program,
    successor: Option<String>,
}

fn classify_upgrade(
    before: &Program,
    after: &Program,
    old: &Lock,
    next: &Lock,
) -> Result<(Vec<Change>, Vec<String>)> {
    if before.web_link_input.is_some() && before.web_link_input != after.web_link_input {
        return Err(refused("An upgrade cannot change checked web link inputs"));
    }
    if before
        .item_archive
        .as_ref()
        .is_some_and(|archive| archive.protects_records())
        && (after
            .public_record
            .as_ref()
            .map(super::public_record::Lookup::relation)
            != before
                .public_record
                .as_ref()
                .map(super::public_record::Lookup::relation)
            || after
                .item_archive
                .as_ref()
                .is_none_or(|archive| !archive.protects_records()))
    {
        return Err(refused(
            "An upgrade cannot remove checked archive protection",
        ));
    }
    if before.digest != after.digest
        && (before.compiled.kept_flat_map().is_some() || after.compiled.kept_flat_map().is_some())
    {
        let prior = before.compiled.kept_flat_map();
        let candidate = after.compiled.kept_flat_map();
        let (Some(prior), Some(candidate)) = (prior, candidate) else {
            return Err(refused("A kept rebuild needs an existing kept output"));
        };
        let mut plan = after.plan.clone();
        plan["view"] = before.plan["view"].clone();
        let mut lock = after.field_lock.clone();
        if let Some(lock) = &mut lock {
            lock["revision"] = json!(old.revision);
        }
        if prior.output != candidate.output
            || prior.relation != candidate.relation
            || prior.issuer_scoped != candidate.issuer_scoped
            || plan != before.plan
            || lock != before.field_lock
            || next.revision.checked_sub(1) != Some(old.revision)
            || before.layout_source != after.layout_source
            || before.private_space != after.private_space
            || before.predict != after.predict
        {
            return Err(refused(
                "A kept rebuild must preserve the source, audience, lock and events",
            ));
        }
        return Ok((Vec::new(), Vec::new()));
    }
    if before.compiled.direct_nearest().is_some() || after.compiled.direct_nearest().is_some() {
        return Err(refused("Nearest plan upgrades require an index migration"));
    }
    if before.digest == LUNCH_V7 && after.digest == LUNCH_V8 {
        if !compare(old, next)?.is_empty()
            || before.plan["tables"] != after.plan["tables"]
            || before.plan["initial"] != after.plan["initial"]
            || before.plan["events"].as_object().is_none_or(|events| {
                events
                    .iter()
                    .any(|(name, event)| after.plan["events"][name] != *event)
            })
            || before.predict != after.predict
            || before.private_space != after.private_space
            || before.layout_source != after.layout_source
        {
            return Err(refused(
                "The dated visit cutover changes existing storage or commands",
            ));
        }
        return Ok((Vec::new(), vec!["logVisitOn".into()]));
    }
    if before.digest == LUNCH_V6 && after.digest == LUNCH_V7 {
        // The reviewed plan adds an empty host-managed visit relation and
        // leaves the existing dated ballot tables and admission rules intact.
        if !compare(old, next)?.is_empty()
            || before.plan["initial"] != after.plan["initial"]
            || before.predict != after.predict
            || before.private_space != after.private_space
            || before.layout_source != after.layout_source
        {
            return Err(refused("The visit cutover changes existing row storage"));
        }
        return Ok((Vec::new(), vec!["logVisit".into(), "removeVisit".into()]));
    }
    if before.digest == LUNCH_V5 && after.digest == LUNCH_V6 {
        // The new public view uses dated issuer marks. The stopped operator
        // preserves old rows and records the visible first-day carry separately.
        let mut schema = old.clone();
        if let Some(declarations) = schema.declarations.as_mut() {
            for site in declarations {
                if matches!(site.path.as_slice(), [kind, verb, table]
                    if kind == "write" && matches!(verb.as_str(), "cast" | "clearMyVote") && table == "votes")
                {
                    // Retire the two old write sites without renumbering or
                    // reusing their identities for the new period relation.
                    site.retired = true;
                }
            }
        }
        if !compare(&schema, next)?.is_empty()
            || before.plan["initial"] != after.plan["initial"]
            || before.predict != after.predict
            || before.private_space != after.private_space
            || before.layout_source != after.layout_source
        {
            return Err(refused("The period cutover changes existing row storage"));
        }
        return Ok((Vec::new(), vec!["resetVotes".into()]));
    }
    if before.digest == LUNCH_V3 && after.digest == LUNCH_V4 {
        // Only this reviewed executable gains host claims and host-gated writes.
        // The new relation starts empty; a populated roster grants nobody a role.
        let mut schema = old.clone();
        let options = schema
            .relations
            .iter_mut()
            .find(|relation| relation.name == "options")
            .ok_or_else(|| refused("The poll options relation is missing"))?;
        options.write = "writer".into();
        schema.relations.push(
            next.relations
                .iter()
                .find(|relation| relation.name == "hosts")
                .ok_or_else(|| refused("The host claims relation is missing"))?
                .clone(),
        );
        if !compare(&schema, next)?.is_empty() {
            return Err(refused("The host upgrade changes existing field storage"));
        }
        return Ok((
            Vec::new(),
            vec!["addOption".into(), "claimHost".into(), "editOption".into()],
        ));
    }
    let changes = compare(old, next)?;
    let new_chat_action = match (before.digest.as_str(), after.digest.as_str()) {
        (FABRICHAT_V3, FABRICHAT_V4) => Some("setReaction"),
        (FABRICHAT_V4, FABRICHAT_V5) => Some("editMessage"),
        _ => None,
    };
    if let Some(action) = new_chat_action {
        if !changes.is_empty()
            || before.layout_source != after.layout_source
            || before.private_space != after.private_space
            || before.predict != after.predict
        {
            return Err(refused(
                "The FabriChat upgrade changes existing field storage",
            ));
        }
        return Ok((changes, vec![action.into()]));
    }
    if before.digest == super::topics_activity::TOPICS_V5
        && after.digest == super::topics_activity::TOPICS_V6
    {
        if !changes.is_empty()
            || before.plan["initial"] != after.plan["initial"]
            || before.predict != after.predict
            || before.private_space != after.private_space
            || before.layout_source != after.layout_source
        {
            return Err(refused("The Topics link upgrade changes existing storage"));
        }
        return Ok((changes, vec!["addLink".into(), "retractLink".into()]));
    }
    if before.digest == super::topics_activity::TOPICS_V6
        && after.digest == super::topics_activity::TOPICS_V7
    {
        if !changes.is_empty()
            || before.plan["initial"] != after.plan["initial"]
            || before.predict != after.predict
            || before.private_space != after.private_space
            || before.layout_source != after.layout_source
        {
            return Err(refused(
                "The Topics activity upgrade changes existing storage",
            ));
        }
        return Ok((changes, Vec::new()));
    }
    if before.digest == HOME_V4 && after.digest == HOME_V5 {
        if !changes.is_empty()
            || before.plan["initial"] != after.plan["initial"]
            || before.predict != after.predict
            || before.private_space != after.private_space
            || before.layout_source != after.layout_source
        {
            return Err(refused("The favorites upgrade changes existing storage"));
        }
        return Ok((changes, vec!["addFavorite".into(), "removeFavorite".into()]));
    }
    if before.digest == HOME_V3 && after.digest == HOME_V4 {
        // The two new actor-scoped relations start empty. The original profile remains in place.
        if !changes.is_empty() {
            return Err(refused(
                "The profile upgrade changes existing field storage",
            ));
        }
        return Ok((
            changes,
            vec![
                "createProfile".into(),
                "editNamedProfile".into(),
                "selectProfile".into(),
            ],
        ));
    }
    let events = check_interfaces(before, after, &changes)?;
    Ok((changes, events))
}

fn serialized(program: &Program) -> Result<String> {
    Ok(json!({
        "plan": program.plan,
        "collections": program.layout_source,
        "collectionInputs": program.collection_inputs,
        "attachmentView": program.attachment_view,
        "roomAdmission": program.room_admission,
        "roomDirectory": program.room_directory,
        "fieldLock": program.field_lock.as_ref().ok_or_else(|| refused("The installed plan has no field lock"))?,
        "source": program.source.as_deref(),
        "display": program.display.as_ref(),
        "civilCalendar": program.civil_calendar,
        "booleanUndo": program.boolean_undo,
    }).to_string())
}

pub(super) fn restore_programs(
    db: &Connection,
    programs: &mut BTreeMap<String, Program>,
) -> Result<()> {
    for (workload, program) in programs {
        let artifact: Option<(String, String)> = db
            .query_row(
                "SELECT version.digest,version.artifact FROM crr_plan_cutovers AS cutover
             JOIN crr_plan_versions AS version USING(workload,revision)
             WHERE workload=?1 ORDER BY revision DESC LIMIT 1",
                [workload],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        if let Some((digest, artifact)) = artifact {
            let installed: Artifact = serde_json::from_str(&artifact)?;
            let mut updated = installed.program(program)?;
            if digest != updated.digest {
                return Err(refused(
                    "The installed plan artifact does not match its digest",
                ));
            }
            let lock = check_lock(&installed.field_lock, &updated)?;
            if let Some(builtin) = &program.field_lock
                && check_lock(builtin, program)?.lineage != lock.lineage
            {
                return Err(refused(
                    "The database installed a plan from a foreign lineage",
                ));
            }
            // A presentation-only rollout can name the already installed public lookup.
            if program.item_key.is_some()
                && (updated.item_key.is_none()
                    || updated.item_key.map(super::ItemKey::name)
                        == program.item_key.map(super::ItemKey::name))
                && (updated.item_archive.is_none()
                    || updated
                        .item_archive
                        .as_ref()
                        .zip(program.item_archive.as_ref())
                        .is_some_and(|(old, current)| old.can_refresh_detail_from(current)))
                && updated.digest == program.digest
                && updated.public_record == program.public_record
                && let (Some(old_lock), Some(release_lock)) =
                    (&updated.field_lock, &program.field_lock)
            {
                let mut expected = release_lock.clone();
                expected["revision"] = old_lock["revision"].clone();
                if &expected == old_lock {
                    if updated.activity_window.is_none()
                        && old_lock["revision"].as_u64() < release_lock["revision"].as_u64()
                    {
                        updated.activity_window.clone_from(&program.activity_window);
                    }
                    updated.item_key = program.item_key;
                    if old_lock["revision"].as_u64() < release_lock["revision"].as_u64() {
                        updated.item_archive.clone_from(&program.item_archive);
                    }
                    if updated.public_item_window.is_none()
                        && old_lock["revision"].as_u64() < release_lock["revision"].as_u64()
                    {
                        updated
                            .public_item_window
                            .clone_from(&program.public_item_window);
                    }
                    if updated.public_edited_window.is_none()
                        && old_lock["revision"].as_u64() < release_lock["revision"].as_u64()
                    {
                        updated
                            .public_edited_window
                            .clone_from(&program.public_edited_window);
                    }
                    if updated.public_prose_references.is_none()
                        && old_lock["revision"].as_u64() < release_lock["revision"].as_u64()
                    {
                        updated
                            .public_prose_references
                            .clone_from(&program.public_prose_references);
                    }
                    updated.topics_item_discussion = program.topics_item_discussion
                        && updated.item_archive == program.item_archive;
                }
            }
            // Restore the release grant only for identical checked artifact content.
            updated.current_stale_view =
                program.current_stale_view && serialized(&updated)? == serialized(program)?;
            *program = updated;
        } else if !program.predecessors.is_empty() {
            let mut select =
                db.prepare("SELECT DISTINCT plan_hash FROM spaces WHERE workload=?1")?;
            let digests = select
                .query_map([workload], |row| row.get::<_, String>(0))?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            match digests.as_slice() {
                [] => {}
                [digest] if *digest == program.digest => {}
                [digest] => {
                    let prior = program.predecessors.get(digest).ok_or_else(|| {
                        refused("The database requires an unavailable predecessor plan")
                    })?;
                    *program = prior.program.clone();
                }
                _ => return Err(refused("A workload has conflicting installed plan digests")),
            }
        }
        super::locked_primitive::check(db, workload, program)?;
    }
    Ok(())
}

fn migrate_relation(
    tx: &Transaction<'_>,
    workload: &str,
    revision: u64,
    change: &Change,
    defaults: &Map<String, Value>,
    typed: Option<&(
        super::locked_primitive::Layout,
        super::locked_primitive::Layout,
    )>,
) -> Result<(u64, u64)> {
    let added = change
        .new
        .iter()
        .filter(|(name, _)| !change.old.contains_key(*name))
        .map(|(name, field)| {
            let value = defaults
                .get(&field.id)
                .filter(|value| scalar(value, field))
                .ok_or_else(|| refused("A new field lacks a typed default"))?;
            Ok((name, value))
        })
        .collect::<Result<Vec<_>>>()?;
    let removed: Vec<_> = change
        .old
        .iter()
        .filter(|(name, _)| !change.new.contains_key(*name))
        .collect();
    let mut archive = tx.prepare(
        "INSERT INTO crr_retired_columns(workload,revision,scope,relation,row_key,issuer,values_json)
         VALUES (?1,?2,?3,?4,?5,?6,?7)",
    )?;
    let mut transform = |scope: &str, key: &str, mut body: Map<String, Value>| {
        if body.len() != change.old.len()
            || change
                .old
                .iter()
                .any(|(name, field)| !body.get(name).is_some_and(|value| scalar(value, field)))
        {
            return Err(refused(
                "A stored row does not match its installed field lock",
            ));
        }
        let issuer = body
            .get("issuer")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut archived = Map::new();
        for (name, field) in &removed {
            archived.insert(
                field.id.clone(),
                body.remove(*name).expect("the old row was checked"),
            );
        }
        let retired = archived.len() as u64;
        if retired != 0 {
            archive.execute(params![
                workload,
                revision,
                scope,
                change.relation,
                key,
                issuer,
                Value::Object(archived).to_string()
            ])?;
        }
        for (name, value) in &added {
            body.insert((*name).clone(), (*value).clone());
        }
        Ok((body, retired))
    };
    if let Some(layouts) = typed {
        return super::locked_primitive::rewrite(
            tx,
            workload,
            &change.relation,
            layouts,
            transform,
        );
    }
    super::row_storage::demote_for_upgrade(tx, workload, &change.relation)?;
    let scopes = {
        let mut select = tx.prepare("SELECT scope FROM spaces WHERE workload=?1 ORDER BY scope")?;
        select
            .query_map([workload], |row| row.get::<_, String>(0))?
            .collect::<rusqlite::Result<Vec<_>>>()?
    };
    let mut updated = 0;
    let mut retained = 0;
    for scope in scopes {
        let mut cursor = None;
        loop {
            let rows = {
                let boundary = if cursor.is_some() {
                    "row_key>?4"
                } else {
                    "row_key>=?4"
                };
                let mut select = tx.prepare(&format!(
                    "SELECT row_key,body FROM rows WHERE workload=?1 AND scope=?2 AND relation=?3
                     AND {boundary} ORDER BY row_key LIMIT 256"
                ))?;
                select
                    .query_map(
                        params![
                            workload,
                            scope,
                            change.relation,
                            cursor.as_deref().unwrap_or("")
                        ],
                        |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)),
                    )?
                    .collect::<rusqlite::Result<Vec<_>>>()?
            };
            if rows.is_empty() {
                break;
            }
            let mut write = tx.prepare(
            "UPDATE rows SET body=?1 WHERE workload=?2 AND scope=?3 AND relation=?4 AND row_key=?5",
        )?;
            for (key, body) in rows {
                let (body, fields) = transform(&scope, &key, serde_json::from_str(&body)?)?;
                retained += fields;
                write.execute(params![
                    Value::Object(body).to_string(),
                    workload,
                    scope,
                    change.relation,
                    key
                ])?;
                updated += 1;
                cursor = Some(key);
            }
        }
    }
    Ok((updated, retained))
}

impl Store {
    pub(crate) fn installed_digest(&self, workload: &str) -> Result<&str> {
        self.programs
            .get(workload)
            .map(|program| program.digest.as_str())
            .ok_or_else(|| refused("Unknown installed workload"))
    }

    pub(super) fn check_transform(
        &self,
        workload: &str,
        request: &super::transform::Transform,
    ) -> Result<super::locked_primitive::Layout> {
        let old = self
            .programs
            .get(workload)
            .ok_or_else(|| refused("Unknown installed workload"))?;
        let from = check_lock(
            old.field_lock
                .as_ref()
                .ok_or_else(|| refused("Missing field lock"))?,
            old,
        )?;
        if request.expected_digest != old.digest || request.expected_lock_revision != from.revision
        {
            return Err(Failure::new(409, "The migration predecessor changed"));
        }
        let next = request.artifact.program(old)?;
        let to = check_lock(&request.artifact.field_lock, &next)?;
        let (changes, events) = classify_upgrade(old, &next, &from, &to)?;
        if old.source_file.is_some()
            || old.source.is_none()
            || old.private_space
            || old.predict
            || !old.compiled.all_rows_visible()
            || !old.layouts.is_empty()
            || old.windows.is_some()
            || !old.child_bindings.is_empty()
            || old.display != next.display
            || old.plan["tables"] != next.plan["tables"]
            || old.plan["view"] != next.plan["view"]
            || !changes.is_empty()
            || !events.is_empty()
            || to.revision.checked_sub(1) != Some(from.revision)
        {
            return Err(refused(
                "A transform needs a compatible local public typed relation",
            ));
        }
        if self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM crr_declared_policy)
              OR EXISTS(SELECT 1 FROM crr_view_grant)
              OR EXISTS(SELECT 1 FROM crr_confidentiality)
              OR EXISTS(SELECT 1 FROM crr_integrity)",
            [],
            |row| row.get::<_, bool>(0),
        )? {
            return Err(refused(
                "Labeled stores need a label-preserving migration proof",
            ));
        }
        let kind = request.operation()?.kind();
        super::locked_primitive::layouts(&self.db, workload)?
            .into_iter()
            .find(|(relation, layout)| {
                relation == &request.relation
                    && layout.storage_by_kind(&request.field_id, kind).is_some()
            })
            .map(|(_, layout)| layout)
            .ok_or_else(|| refused("Select an existing locked field of the operation type"))
    }

    pub(super) fn complete_transform(
        &mut self,
        workload: &str,
        request: super::transform::Transform,
        layout: super::locked_primitive::Layout,
    ) -> Result<Value> {
        let expected = (request.expected_digest, request.expected_lock_revision);
        self.cutover_workload(
            workload,
            request.artifact,
            Map::new(),
            Some(expected),
            Some(layout),
        )
    }

    pub(crate) fn upgrade_online(
        &mut self,
        workload: &str,
        request: OnlineUpgrade,
    ) -> Result<Value> {
        self.cutover_workload(
            workload,
            request.artifact,
            request.defaults,
            Some((request.expected_digest, request.expected_lock_revision)),
            None,
        )
    }

    /// Upgrades all populated instances of one workload in this locked database.
    pub(crate) fn upgrade_workload(
        &mut self,
        workload: &str,
        artifact: Artifact,
        defaults: Map<String, Value>,
    ) -> Result<Value> {
        self.cutover_workload(workload, artifact, defaults, None, None)
    }

    fn cutover_workload(
        &mut self,
        workload: &str,
        mut artifact: Artifact,
        defaults: Map<String, Value>,
        expected: Option<(String, u64)>,
        shadow: Option<super::locked_primitive::Layout>,
    ) -> Result<Value> {
        if shadow.is_none() && super::transform::staged(&self.db, workload)? {
            return Err(Failure::new(
                409,
                "Complete the staged transformation first",
            ));
        }
        let old = self
            .programs
            .get(workload)
            .ok_or_else(|| refused("Unknown installed workload"))?;
        let previous_artifact = self.pattern_artifact(workload)?;
        if let Some(previous) = &previous_artifact {
            if previous.source.is_some() && artifact.source.as_ref().is_none_or(String::is_empty) {
                return Err(refused(
                    "An upgrade must include the rewritten authoring source",
                ));
            }
            if artifact.display.is_none() {
                artifact.display = previous.display.clone();
            } else if let Some(display) = artifact.display.as_mut().and_then(Value::as_object_mut)
                && !display.contains_key("title")
                && let Some(title) = previous
                    .display
                    .as_ref()
                    .and_then(|value| value.get("title"))
            {
                display.insert("title".to_owned(), title.clone());
            }
        }
        let old_lock = check_lock(
            old.field_lock
                .as_ref()
                .ok_or_else(|| refused("The installed plan has no field lock"))?,
            old,
        )?;
        if let Some((digest, revision)) = &expected
            && (digest != &old.digest || *revision != old_lock.revision)
        {
            return Err(Failure::new(
                409,
                "The installed version changed. Reload the current plan and lock",
            ));
        }
        let linked = self.link_child(&mut artifact)?;
        let mut next = artifact.program(old)?;
        if old.public_search.is_some() && old.public_search != next.public_search {
            return Err(refused(
                "A changed public search binding requires a separate installation",
            ));
        }
        if old.room_admission.is_some() && old.room_admission != next.room_admission {
            return Err(refused("The upgrade changes the named room admission rule"));
        }
        artifact.room_admission = next.room_admission;
        artifact.room_directory.clone_from(&next.room_directory);
        artifact
            .collection_inputs
            .as_mut()
            .clone_from(&next.collection_inputs);
        if let Some(previous) = old.attachment_view.as_deref()
            && next.attachment_view.as_deref().is_none_or(|current| {
                !current.has_same_relation(previous) || !previous.keeps_composers(current)
            })
        {
            return Err(refused(
                "The upgrade changes the attachment owner relation or a composer binding",
            ));
        }
        artifact.attachment_view.clone_from(&next.attachment_view);
        if old.digest == LUNCH_V3
            && next.digest == LUNCH_V4
            && (workload != "lunch_poll" || !defaults.is_empty())
        {
            return Err(refused(
                "The host-claim transition applies only to Lunch Poll without migration defaults",
            ));
        }
        if matches!(
            (old.digest.as_str(), next.digest.as_str()),
            (HOME_V2, HOME_V3) | (HOME_V3, HOME_V4) | (HOME_V4, HOME_V5)
        ) && (workload != "home" || !defaults.is_empty())
        {
            return Err(refused(
                "The retained Home transitions apply only to Home without migration defaults",
            ));
        }
        if matches!(
            (old.digest.as_str(), next.digest.as_str()),
            (FABRICHAT_V3, FABRICHAT_V4)
                | (FABRICHAT_V4, FABRICHAT_V5)
                | (FABRICHAT_V5, FABRICHAT_V6)
                | (FABRICHAT_V6, FABRICHAT_V8)
                | (FABRICHAT_V8, FABRICHAT_V20)
        ) && (workload != "fabrichat" || !defaults.is_empty())
        {
            return Err(refused(
                "The retained FabriChat transitions apply only to FabriChat without migration defaults",
            ));
        }
        let carries_lunch = old.digest == LUNCH_V5 && next.digest == LUNCH_V6;
        if old.civil_calendar != next.civil_calendar && !carries_lunch {
            return Err(refused("The upgrade changes the declared civil calendar"));
        }
        artifact.civil_calendar = next.civil_calendar;
        let carry = if carries_lunch {
            if workload != "lunch_poll" || next.display.get("periodCarry").is_some() {
                return Err(refused(
                    "The retained period carry requires its reviewed recipe",
                ));
            }
            Some(super::period_carry::Recipe::historical_lunch(old, &next)?)
        } else if let Some(declaration) = next.display.get("periodCarry") {
            super::period_carry::Recipe::selected(old, &next, declaration)?
        } else {
            None
        };
        if carry.is_some() && (expected.is_some() || !defaults.is_empty()) {
            return Err(refused(
                "A civil-period carry requires a stopped upgrade without defaults",
            ));
        }
        let next_lock = check_lock(&artifact.field_lock, &next)?;
        let (changes, added_events) = classify_upgrade(old, &next, &old_lock, &next_lock)?;
        let rebuild = old.digest != next.digest && next.compiled.kept_flat_map().is_some();
        if rebuild && (expected.is_some() || !defaults.is_empty()) {
            return Err(refused(
                "Rebuild the kept output on a stopped host without defaults",
            ));
        }
        if expected.is_some() {
            // An online presentation change can reuse the live occurrence handles
            // when the provider, executable and complete lock still match.
            let pinned_presentation = linked
                && previous_artifact.as_ref().is_some_and(|prior| {
                    let mut lock = prior.field_lock.clone();
                    lock["revision"] = json!(next_lock.revision);
                    let mut display = next.display.as_ref().clone();
                    display["template"] = old.display["template"].clone();
                    old.digest == next.digest
                        && lock == artifact.field_lock
                        && prior.collections == artifact.collections
                        && &display == old.display.as_ref()
                });
            if old.source_file.is_some()
                || old.source.is_none()
                || artifact.source.as_ref().is_none_or(String::is_empty)
                || (!pinned_presentation
                    && (old.display.as_ref() != next.display.as_ref()
                        || !old.child_bindings.is_empty()))
                || next_lock.revision.checked_sub(1) != Some(old_lock.revision)
                || !added_events.is_empty()
                || old_lock.relations.len() != next_lock.relations.len()
                || changes.iter().any(|change| {
                    change
                        .old
                        .keys()
                        .any(|field| !change.new.contains_key(field))
                })
            {
                return Err(refused(
                    "Online upgrade requires a compatible installed field rename or addition",
                ));
            }
            let additions = changes
                .iter()
                .flat_map(|change| {
                    change
                        .new
                        .iter()
                        .filter(|(name, _)| !change.old.contains_key(*name))
                })
                .map(|(_, field)| field)
                .collect::<Vec<_>>();
            if additions.len() > ONLINE_FIELD_LIMIT
                || defaults.len() != additions.len()
                || serde_json::to_vec(&defaults)?.len() > 8192
                || additions.iter().any(|field| {
                    !defaults.get(&field.id).is_some_and(|value| {
                        scalar(value, field) && value.as_str().is_none_or(|text| text.len() <= 1024)
                    })
                })
            {
                return Err(refused(
                    "Online upgrade requires one bounded typed default per added field",
                ));
            }
        }
        let tx = self
            .db
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        self.writer.check_epoch(&tx)?;
        if expected.is_some() {
            if old.public_search.is_none() && next.public_search.is_some() {
                return Err(refused(
                    "Adopting a new public search index requires a stopped upgrade",
                ));
            }
            let registered: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM crr_installed_patterns WHERE name=?1)",
                [workload],
                |row| row.get(0),
            )?;
            if !registered {
                return Err(refused("Online upgrade requires an installed workload"));
            }
            if !changes.is_empty() {
                let (rows, bytes): (usize, usize) = tx.query_row(
                    "SELECT count(*),coalesce(sum(length(CAST(body AS BLOB))),0)
                     FROM (SELECT body FROM row_values WHERE workload=?1 LIMIT ?2)",
                    params![workload, ONLINE_ROW_LIMIT + 1],
                    |row| Ok((row.get(0)?, row.get(1)?)),
                )?;
                if rows > ONLINE_ROW_LIMIT || bytes > ONLINE_BYTES_LIMIT {
                    return Err(refused("Online addition exceeds its row or byte bound"));
                }
            }
        }
        let (instances, other): (u64, u64) = tx.query_row(
            "SELECT count(*), count(CASE WHEN plan_hash<>?2 THEN 1 END) FROM spaces WHERE workload=?1",
            params![workload, old.digest],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )?;
        if instances == 0 || other != 0 {
            return Err(refused(
                "The database does not contain one installed plan for this workload",
            ));
        }
        if carry.is_some() && (instances != 1 || super::has_cfc_metadata(&tx)?) {
            return Err(refused(
                "A civil-period carry requires one unlabeled public scope",
            ));
        }
        if !changes.is_empty() || !added_events.is_empty() {
            let carries_policy: bool = tx.query_row(
                "SELECT EXISTS(SELECT 1 FROM crr_declared_policy)
                      OR EXISTS(SELECT 1 FROM crr_view_grant)
                      OR EXISTS(SELECT 1 FROM crr_confidentiality)
                      OR EXISTS(SELECT 1 FROM crr_integrity)",
                [],
                |row| row.get(0),
            )?;
            if carries_policy {
                return Err(refused(
                    "A labeled database requires a verified migration function",
                ));
            }
        }
        if rebuild && super::has_cfc_metadata(&tx)? {
            return Err(refused("A kept rebuild requires an unlabeled store"));
        }
        let primitive = super::locked_primitive::cutover(&tx, workload, old, &next)?;
        super::mixed_rows::install_program(&tx, workload, &next)?;
        super::locked_text::install_program(&tx, workload, &next)?;

        let boundary: i64 = tx.query_row(
            "SELECT coalesce(max(sequence),0) FROM event_batches",
            [],
            |row| row.get(0),
        )?;
        let previous_encoded = match previous_artifact {
            Some(previous) => serde_json::to_string(&previous)?,
            None => serialized(old)?,
        };
        tx.execute(
            "INSERT OR IGNORE INTO crr_plan_versions(workload,revision,digest,artifact) VALUES (?1,?2,?3,?4)",
            params![workload, old_lock.revision, old.digest, previous_encoded],
        )?;
        tx.execute(
            "INSERT INTO crr_plan_versions(workload,revision,digest,artifact) VALUES (?1,?2,?3,?4)",
            params![
                workload,
                next_lock.revision,
                next.digest,
                serde_json::to_string(&artifact)?
            ],
        )?;
        let mut updated = 0;
        let mut retired = 0;
        for change in &changes {
            let (rows, fields) = migrate_relation(
                &tx,
                workload,
                next_lock.revision,
                change,
                &defaults,
                primitive.rewritten.get(&change.relation),
            )?;
            updated += rows;
            retired += fields;
        }
        let transformed = shadow
            .map(|layout| {
                super::transform::swap(&tx, workload, &layout, next_lock.revision, boundary)
            })
            .transpose()?;
        primitive.finish(&tx, workload)?;
        super::public_search::install(&tx, workload, &next)?;
        super::public_item_window::install(&tx, workload, &next)?;
        super::public_prose_references::install(&tx, workload, &next)?;
        super::public_edited_window::install(&tx, workload, &next)?;
        if updated > 0 || transformed.is_some() {
            super::public_item_window::rebuild(&tx, workload, &next)?;
            super::public_prose_references::rebuild(&tx, workload, &next)?;
            super::public_edited_window::rebuild(&tx, workload, &next)?;
        }
        if workload == "topics" {
            super::topics_search::retire_legacy_index(&tx, &next)?;
        }
        super::locked_primitive::check(&tx, workload, &next)?;
        super::collection_inputs::bind(&tx, workload, &next)?;
        super::chat_files::bind(&tx, workload, &next)?;
        super::room_access::pin(&tx, workload, &next)?;
        next.install_windows(workload, &tx)?;
        let evidence = carry
            .map(|recipe| recipe.apply(&tx, workload, old))
            .transpose()?;
        if old.digest != next.digest || expected.is_some() {
            tx.execute(
                "UPDATE spaces SET plan_hash=?2,revision=revision+1 WHERE workload=?1",
                params![workload, next.digest],
            )?;
        }
        if workload == "topics" && super::topics_activity::supported(&next) {
            super::topics_activity::install(&tx)?;
            if super::topics_links::supported(&next) {
                super::topics_links::install(&tx)?;
            }
        }
        if expected.is_some()
            && (old.digest.as_str(), next.digest.as_str())
                == (
                    super::topics_activity::TOPICS_V6,
                    super::topics_activity::TOPICS_V7,
                )
        {
            return Err(refused(
                "Adopting the Topics activity clock requires a stopped upgrade",
            ));
        }
        super::topics_activity::adopt_authored(&tx, workload, old, &next)?;
        super::activity_rank::bind(&tx, workload, &next)?;
        if updated > 0 || transformed.is_some() {
            super::activity_rank::rebuild(&tx, workload, &next)?;
        }
        let rebuilt = rebuild
            .then(|| super::kept_rows::rebuild(&tx, workload, &next))
            .transpose()?;
        let mut report = json!({
            "workload": workload,
            "from": old.digest,
            "to": next.digest,
            "lockRevision": next_lock.revision,
            "instances": instances,
            "rewrittenRows": updated,
            "addedEvents": added_events,
            "retainedFields": retired,
            "throughBatch": boundary,
        });
        if let Some(count) = rebuilt {
            report["rebuiltSourceRows"] = json!(count);
        }
        if let Some(progress) = transformed {
            report["transformation"] = progress;
        }
        if let Some(evidence) = evidence {
            report[if carries_lunch {
                "undatedVoteCarry"
            } else {
                "periodCarry"
            }] = evidence;
        }
        tx.execute(
            "INSERT INTO crr_plan_cutovers(workload,revision,through_batch,prior_digest,report) VALUES (?1,?2,?3,?4,?5)",
            params![workload, next_lock.revision, boundary, old.digest, report.to_string()],
        )?;
        if expected.is_some() || rebuild {
            tx.execute(
                "UPDATE crr_installed_patterns SET digest=?2,artifact=?3 WHERE name=?1",
                params![workload, next.digest, serde_json::to_string(&artifact)?],
            )?;
        }
        tx.commit()?;
        self.programs.insert(workload.into(), next);
        self.shared_views.remove(workload);
        self.image = Default::default();
        Ok(report)
    }
}

#[cfg(test)]
#[path = "upgrade_tests.rs"]
mod tests;
