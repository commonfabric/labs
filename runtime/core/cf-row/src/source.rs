//! Compiler-derived bindings and locks for the authenticated home root.
use commonfabric_core_client::{
    Address, Client, Condition, Failure, Id, Result, Save, SourceBundle, fixed, space,
};
use commonfabric_core_compiler::{
    CompileRequest, PlanLock, lock::default_lineage, resolve_bindings,
};
use serde_json::{Value as Json, json};

/// Supplies the principal only for the authenticated home root.
pub async fn root_bindings(
    client: &mut Client,
    base: &Address,
    lineage: Id,
    mut bindings: Json,
) -> Result<Json> {
    if base.space() == Some(client.principal().as_str())
        && let Some(row) = client.catalog_row(base, "lineages", lineage).await?
        && row["4"] == true
    {
        let hash = fixed(row["2"].as_str().ok_or("Missing plan hash")?)?;
        let source = client.source(base, hash).await?;
        if let Some(text) = source["lock"].as_str() {
            let lock = PlanLock::parse(text).map_err(|_| "Invalid installed lock")?;
            if let Some(input) = lock.principal_input("owner")
                && let Some(map) = bindings.as_object_mut()
            {
                map.entry(input.to_string())
                    .or_insert_with(|| json!(client.principal().as_str()));
            }
        }
    }
    Ok(bindings)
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
    if let Some(text) = reply["lock"].as_str() {
        PlanLock::parse(text).map_err(|_| "Invalid returned lock")?;
    }
    Ok(reply)
}
