//! Reads the store's scalar projections and decodes typed payloads with
//! the native store types. Only the private working image enters this module.

use super::*;
use commonfabric_core_store::outbox::OutboxResponse;
use rusqlite::{OptionalExtension, types::ValueRef};

fn exists(db: &Connection, table: &str) -> Result<bool> {
    Ok(db
        .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name=?")?
        .exists([table])?)
}

// A standalone checkpoint may omit the monotone sidecars. Supply only
// the recorded prefix for Store::open to validate against the projection.
pub fn prepare(db: &Connection, path: &str) -> Result<()> {
    let origin = db
        .query_row("SELECT v FROM meta WHERE k='store_instance_id'", [], |r| {
            r.get::<_, [u8; 32]>(0)
        })
        .optional()?
        .ok_or("Missing store identity")?;
    for (suffix, table, columns) in [
        (".members", "member_changes", "position,subject,role"),
        (".invitations", "invitation_log", "position,event"),
    ] {
        let journal = format!("{path}{suffix}");
        if std::path::Path::new(&journal).exists()
            || !exists(db, table)?
            || !db.prepare(&format!("SELECT 1 FROM {table}"))?.exists([])?
        {
            continue;
        }
        let side = Connection::open(journal)?;
        side.execute("ATTACH DATABASE ? AS snapshot", [path])?;
        side.execute_batch(&format!(
            "CREATE TABLE origin(singleton INTEGER PRIMARY KEY,id BLOB);
          CREATE TABLE changes AS SELECT {columns} FROM snapshot.{table}"
        ))?;
        side.execute("INSERT INTO origin VALUES(1,?)", [origin])?;
    }
    Ok(())
}

pub fn position(n: u64) -> Json {
    if n > 9007199254740991 {
        json!(n.to_string())
    } else {
        json!(n)
    }
}

fn value(table: &str, column: &str, raw: ValueRef<'_>) -> Result<Json> {
    Ok(match raw {
        ValueRef::Null => Json::Null,
        ValueRef::Integer(i) if i.unsigned_abs() > 9007199254740991 => json!(i.to_string()),
        ValueRef::Integer(i) => json!(i),
        ValueRef::Real(v) => json!(v),
        ValueRef::Text(v) => json!(std::str::from_utf8(v)?),
        ValueRef::Blob(b) => match (table, column) {
            ("outbox", "binding") => json!(rmp_serde::from_slice::<
                commonfabric_core_store::outbox::Binding,
            >(b)?),
            ("events", "outcome") => json!(EventOutcome::decode(b)?),
            ("bindings", "payload") => json!(rmp_serde::from_slice::<Binding>(b)?),
            ("overrides", "payload") => json!(rmp_serde::from_slice::<Link>(b)?),
            ("outbox_attempts", "reservation") => json!(rmp_serde::from_slice::<Reservation>(b)?),
            ("outbox_egress", "outcome") => json!(rmp_serde::from_slice::<Egress>(b)?),
            ("outbox_responses", "response") => json!(rmp_serde::from_slice::<OutboxResponse>(b)?),
            _ => json!(hex(b)),
        },
    })
}

fn records(db: &Connection, table: &str, columns: &str) -> Result<Vec<Json>> {
    if !exists(db, table)? {
        return Ok(vec![]);
    }
    let order = if columns == "*" { "1" } else { columns };
    let mut stmt = db.prepare(&format!("SELECT {columns} FROM {table} ORDER BY {order}"))?;
    let fields = stmt
        .column_names()
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
    let mut rows = stmt.query([])?;
    let mut result = vec![];
    while let Some(row) = rows.next()? {
        let mut item = json!({});
        for (i, name) in fields.iter().enumerate() {
            let lower = name.to_ascii_lowercase();
            if lower.contains("secret") || lower.contains("token") {
                continue;
            }
            item[name] = value(table, name, row.get_ref(i)?)?;
        }
        result.push(item);
    }
    Ok(result)
}

pub fn read(db: &Connection, report: &mut Json) -> Result<()> {
    let mut metadata = BTreeMap::new();
    for record in records(
        db,
        "plans",
        "hash,bundle_hash,entry_path,compiler_version,export_name,debug_hash,has_files",
    )? {
        metadata.insert(
            record["hash"]
                .as_str()
                .ok_or("Missing plan hash")?
                .to_owned(),
            record,
        );
    }
    for plan in report["plans"].as_array_mut().unwrap() {
        let key = plan["hash"].as_str().ok_or("Missing executable hash")?;
        let record = metadata.remove(key).ok_or("Mismatched executable hash")?;
        plan.as_object_mut()
            .unwrap()
            .extend(record.as_object().unwrap().clone());
    }
    if !metadata.is_empty() {
        return Err("Missing executable plan".into());
    }
    report["rootInstanceId"] = records(db, "space_root", "instance")?
        .first()
        .map(|v| v["instance"].clone())
        .unwrap_or(Json::Null);
    for (section, table, fields) in [
        ("members", "members", "subject,role,changed_at"),
        (
            "invitations",
            "invitations",
            "id,space,role,addressee,max_uses,uses_spent,expires_at_ms,note,issuer,created_at_position,withdrawn_at_position",
        ),
        (
            "redemptions",
            "redemptions",
            "invitation_id,principal,position,redeemed_at_ms,role_before,role_granted,root",
        ),
        ("names", "names", "name,entity,bound_by"),
        ("instances", "instances", "id,plan,owner,lineage"),
        ("bindings", "bindings", "instance,input,payload"),
        (
            "overrides",
            "overrides",
            "lineage,relation,field,row_id,payload",
        ),
        (
            "events",
            "events",
            "ingress,principal,target,retry_key,batch,outcome",
        ),
        ("outbox", "outbox", "*"),
        (
            "attempts",
            "outbox_attempts",
            "request_id,attempt,reservation",
        ),
        ("egress", "outbox_egress", "request_id,attempt,outcome"),
        (
            "responses",
            "outbox_responses",
            "request_id,ingress,response,label",
        ),
        ("revisions", "pattern_versions", "lineage,revision,hash"),
        ("delegations", "delegations", "*"),
        ("revocations", "revocations", "*"),
        ("actsFor", "acts_for", "*"),
    ] {
        report[section] = json!(records(db, table, fields)?);
    }
    if report["memberChanges"].as_array().unwrap().is_empty() {
        report["memberChanges"] = json!(records(db, "member_changes", "position,subject,role")?);
    }
    Ok(())
}
