//! Retires an identity with nobody present: deletes each space the home
//! space lists that nobody else can read, then the home space (SPACE-24,
//! SPACE-26).

use commonfabric_core_client::{
    Address, Client, ClientError, Entity, Failure, Read, Result, TypedEdit, TypedValue, at,
    parse_lenient, random, usage,
};
use commonfabric_core_store::schema::admin::Role;
use serde_json::{Value, json};

/// Returns whether the principal owns `space`, or `None` when the space
/// reads as missing, which is also how a space with no role for the
/// principal reads (DATA-61).
async fn owns(client: &Client, space: &Address) -> Result<Option<bool>> {
    let me = at(space, Entity::SpaceInstance, vec!["me".into()])?;
    let delivery = match client.read_typed(&me, Read::default()).await {
        Ok(delivery) => delivery,
        Err(ClientError::NotFound(_)) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let owner = TypedValue::Enum(Role::Owner as u32);
    Ok(Some(delivery.changes.into_values().flatten().any(|edit| {
        matches!(edit, TypedEdit::Update(row) if row.fields.iter().any(|f| {
            f.field_name.as_deref() == Some("role") && f.value.as_ref() == Some(&owner)
        }))
    })))
}

/// Returns the first text of each record in the home root's list `name`,
/// leaving out an empty one, which names no space. A record's fields are
/// numbered in the lexical order of their names, so this is the `did` of a
/// row of `spaces` and the `address` of a row of `profiles`. Any other shape
/// is an error.
async fn first_texts(client: &Client, home: &Address, name: &str) -> Result<Vec<String>> {
    let view = at(home, Entity::Root, vec![name.into()])?;
    let delivery = client.read_typed(&view, Read::default()).await?;
    let unexpected = || format!("Unexpected entry in the home space's {name}");
    let mut texts = Vec::new();
    for edit in delivery.changes.into_values().flatten() {
        let TypedEdit::Update(row) = edit else {
            continue;
        };
        for field in row.fields {
            let Some(TypedValue::Array(records)) = field.value else {
                return Err(unexpected().into());
            };
            for record in records {
                let Some(TypedValue::Record(fields)) = record else {
                    return Err(unexpected().into());
                };
                match fields.get(&0) {
                    Some(TypedValue::Text(text)) if text.is_empty() => (),
                    Some(TypedValue::Text(text)) => texts.push(text.clone()),
                    _ => return Err(unexpected().into()),
                }
            }
        }
    }
    Ok(texts)
}

/// Returns the spaces the home space lists: those the person created or
/// joined, which are on the home space's server, and the person's profiles.
async fn listed(client: &Client, home: &Address) -> Result<Vec<Address>> {
    let mut spaces: Vec<Address> = Vec::new();
    for did in first_texts(client, home, "spaces").await? {
        spaces.push(Address::new(
            home.authority().clone(),
            Some(did),
            None,
            vec![],
        )?);
    }
    for text in first_texts(client, home, "profiles").await? {
        let profile = parse_lenient(&text, None).map_err(|_| usage("Invalid profile address"))?;
        let did = profile
            .space()
            .ok_or_else(|| usage("Invalid profile address"))?;
        spaces.push(Address::new(
            profile.authority().clone(),
            Some(did.into()),
            None,
            vec![],
        )?);
    }
    let mut unique = Vec::new();
    for space in spaces {
        if space.space() != home.space() && !unique.contains(&space) {
            unique.push(space);
        }
    }
    Ok(unique)
}

/// Deletes every space the home space lists that nobody else can read, then
/// the home space. The server decides which spaces those are (SPACE-26): it
/// refuses to delete one that another subject can read, and the command
/// keeps it, as it keeps each one the principal does not own and each one
/// on another server. Any other failure stops the run with the home space
/// in place.
pub async fn run(client: &mut Client, confirm: &str) -> Result<Value> {
    if confirm != client.principal().as_str() {
        return Err(usage("Expected --confirm with the principal's DID").into());
    }
    let home = client.home_address()?;
    if owns(client, &home).await?.is_none() {
        return Ok(json!({"status":"retired","deleted":[],"kept":[],"missing":[home.to_string()]}));
    }
    let (mut deleted, mut kept, mut missing) = (Vec::new(), Vec::new(), Vec::new());
    for space in listed(client, &home).await? {
        let address = space.to_string();
        if space.authority() != home.authority() {
            kept.push(json!({"space": address, "reason": "elsewhere"}));
            continue;
        }
        match owns(client, &space).await? {
            None => missing.push(address),
            Some(false) => kept.push(json!({"space": address, "reason": "not-owner"})),
            Some(true) => {
                let reply = client.delete_unshared(&space, random()?).await?.json;
                match (reply["status"].as_str(), reply["class"].as_str()) {
                    (Some("committed"), _) => deleted.push(address),
                    (Some("refused"), Some("evidence")) => {
                        kept.push(json!({"space": address, "reason": "read-by-others"}))
                    }
                    _ => return Err(Failure(reply).into()),
                }
            }
        }
    }
    let reply = client.delete_unshared(&home, random()?).await?.json;
    if reply["status"] != "committed" {
        return Err(Failure(reply).into());
    }
    deleted.push(home.to_string());
    Ok(json!({"status": "retired", "deleted": deleted, "kept": kept, "missing": missing}))
}
