//! Compiler-derived input bindings and lineage locks for installed patterns.
use commonfabric_core_client::{
    Address, Client, Condition, Failure, Id, Result, Save, SourceBundle, fixed, space, usage,
};
use commonfabric_core_compiler::{
    CompileRequest, PlanLock, lock::default_lineage, resolve_bindings,
};
use serde_json::{Value as Json, json};

/// Resolves entry input names to their permanent IDs in the installed lock.
pub async fn instance_bindings(
    client: &mut Client,
    base: &Address,
    lineage: Id,
    bindings: Json,
    root: bool,
) -> Result<Json> {
    let map = bindings
        .as_object()
        .ok_or_else(|| usage("Expected binding object"))?;
    let home = root && base.space() == Some(client.principal().as_str());
    let numeric = map.keys().all(|key| key.parse::<u32>().is_ok());
    if !home && numeric {
        return Ok(bindings);
    }
    let row = client
        .catalog_row(base, "lineages", lineage)
        .await?
        .ok_or_else(|| usage("Unknown lineage"))?;
    if row["4"] != true {
        return if numeric {
            Ok(bindings)
        } else {
            Err(usage("No saved source for input names. Use numeric IDs.").into())
        };
    }
    let hash = fixed(row["2"].as_str().ok_or("Missing plan hash")?)?;
    let source = client.source(base, hash).await?;
    let lock = PlanLock::parse(source["lock"].as_str().ok_or("Missing installed lock")?)
        .map_err(|_| "Invalid installed lock")?;
    let mut resolved = serde_json::Map::new();
    for (key, value) in map {
        let id = if let Ok(id) = key.parse::<u32>() {
            id
        } else {
            let mut ids = lock.exports.active.iter().filter_map(|(path, id)| {
                let (_, name) = path.strip_prefix("input:entry#")?.split_once('.')?;
                (name == key).then_some(*id)
            });
            let id = ids
                .next()
                .ok_or_else(|| usage(&format!("Unknown input {key}")))?;
            if ids.next().is_some() {
                return Err(usage(&format!("Ambiguous input {key}. Use its numeric ID.")).into());
            }
            id
        };
        if resolved.insert(id.to_string(), value.clone()).is_some() {
            return Err(usage(&format!("Repeated input {key}")).into());
        }
    }
    if home && let Some(input) = lock.principal_input("owner") {
        resolved
            .entry(input.to_string())
            .or_insert_with(|| json!(client.principal().as_str()));
    }
    Ok(Json::Object(resolved))
}

/// An unlocked first save can use the lineage already named at genesis.
/// Independent patterns still receive fresh server-assigned lineages.
async fn root_lock(
    client: &mut Client,
    address: &Address,
    bundle: &SourceBundle,
) -> Result<Option<Vec<u8>>> {
    let row = match client.catalog_row(address, "space", space(address)?).await {
        Ok(Some(row)) => row,
        Ok(None) => return Ok(None),
        Err(e)
            if e.downcast_ref::<Failure>()
                .is_some_and(|f| f.0["status"] == "not-found") =>
        {
            return Ok(None);
        }
        Err(e) => return Err(e),
    };
    let Some(root) = row["2"].as_str() else {
        return Ok(None);
    };
    let request = CompileRequest {
        entry: bundle.entry.clone(),
        modules: bundle.modules.clone(),
        lock: None,
        edits: Default::default(),
        lock_mode: commonfabric_core_compiler::LockMode::Init,
        limits: Default::default(),
    };
    if let Ok(analysis) = resolve_bindings(&request)
        && default_lineage(&analysis, &bundle.entry) == root
    {
        let lock = PlanLock::new(root.into())
            .and_then(|l| l.to_json())
            .map_err(|_| "Invalid root lineage")?;
        return Ok(Some(lock.into_bytes()));
    }
    Ok(None)
}

pub async fn save(client: &mut Client, address: &Address, mut save: Save) -> Result<Json> {
    if address.space() == Some(client.principal().as_str())
        && matches!(save.condition, Condition::First)
        && save.bundle.lock.is_none()
        && !save.update_lock
        && let Some(lock) = root_lock(client, address, &save.bundle).await?
    {
        save.bundle.lock = Some(lock);
        save.update_lock = true;
    }

    let reply = client.send_save(address, save).await?;
    check_lock(&reply)?;
    Ok(reply)
}

/// Returns the result of the same save if this client sent one before and got
/// no answer. Otherwise sends `save`. If the server can no longer say what became
/// of the earlier one, the reply names it as `unanswered`.
pub async fn save_again(client: &mut Client, address: &Address, save: Save) -> Result<Json> {
    let Some(earlier) = client.unanswered_save(address, &save)? else {
        return self::save(client, address, save).await;
    };
    if !earlier.expired {
        let reply = client.replay(earlier.event_id).await?;
        if reply["status"] != "unknowable" {
            check_lock(&reply)?;
            return Ok(reply);
        }
    }
    // The revision that the new save names refuses it if the earlier one, or
    // another person's, was installed.
    let mut reply = self::save(client, address, save).await?;
    reply["unanswered"] = json!(hex::encode(earlier.event_id));
    Ok(reply)
}

fn check_lock(reply: &Json) -> Result<()> {
    if let Some(text) = reply["lock"].as_str() {
        PlanLock::parse(text).map_err(|_| "Invalid returned lock")?;
    }
    Ok(())
}
