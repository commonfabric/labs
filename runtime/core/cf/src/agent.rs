//! The space that asked holds the request. A listing across the server
//! carries only its address, identifier and state.

use commonfabric_core_client::{
    Address, Client, Confirmation, Entity, Id, Read, Result, TypedEdit, TypedValue, at, fixed,
    usage,
};
use commonfabric_core_identity::MlDsa65Did;
use serde_json::{Map, Value, json};

use crate::{
    address,
    args::{Agent, AgentRequest, Cli},
    event_id,
};

type Row = Map<String, Value>;

fn instance(text: &str) -> Result<Address> {
    let queue = address(text)?;
    if queue.space().is_none()
        || !queue.tokens().is_empty()
        || !matches!(queue.entity(), None | Some(Entity::SpaceInstance))
    {
        return Err(usage("Expected a space address or its space instance").into());
    }
    at(&queue, Entity::SpaceInstance, vec![])
}

fn value(value: TypedValue, name: &str) -> Result<Value> {
    Ok(match value {
        TypedValue::Text(text) => text.into(),
        TypedValue::Utf16(text) => String::from_utf16_lossy(&text).into(),
        TypedValue::Bool(v) => v.into(),
        TypedValue::Int(v) => v.into(),
        TypedValue::Bytes(v) if name == "claimant" => {
            MlDsa65Did::from_digest(v.try_into().map_err(|_| "Invalid claimant")?)
                .to_string()
                .into()
        }
        TypedValue::Bytes(v) => hex::encode(v).into(),
        _ => return Err("Invalid field in a request".into()),
    })
}

/// Read one space, or use the space instance of the person's home as the
/// starting point for the server's list. No Home pattern is required.
async fn queued(client: &Client, queue: Option<&Address>, wanted: Option<Id>) -> Result<Vec<Row>> {
    let home = client.requester_home()?;
    let view = at(
        queue.unwrap_or(&home),
        Entity::SpaceInstance,
        vec!["requests".into()],
    )?;
    let count = client.limits.window;
    let mut after = None;
    let mut found = Vec::new();
    loop {
        let options = Read {
            count: Some(count),
            after,
            ..if queue.is_some() {
                Read::default()
            } else {
                Read::all_requests()
            }
        };
        let mut stream = client.follow_handle(&view, options).await?;
        let (delivery, more) = stream.next_window().await?;
        let mut last = None;
        for edit in delivery.changes.into_values().flatten() {
            let update = match edit {
                TypedEdit::Place { id, .. } => {
                    last = Some(id);
                    continue;
                }
                TypedEdit::Update(row) if row.support.is_none() => row,
                _ => continue,
            };
            let mut row = Row::new();
            for field in update.fields {
                if let (Some(name), Some(v)) = (field.field_name, field.value) {
                    row.insert(name.clone(), value(v, &name)?);
                }
            }
            let id = row.remove("requestId").ok_or("Missing request ID")?;
            if wanted.is_some_and(|wanted| id != hex::encode(wanted)) {
                continue;
            }
            let target = match queue {
                Some(queue) => queue.clone(),
                None => {
                    let space = row.remove("space").ok_or("Missing request space")?;
                    Address::new(
                        home.authority().clone(),
                        Some(space.as_str().ok_or("Invalid request space")?.into()),
                        Some(Entity::SpaceInstance),
                        vec![],
                    )?
                }
            };
            let state = row.remove("state").unwrap_or_default();
            let status = match state.as_str() {
                Some("waiting") => "pending".into(),
                Some("settled") => "completed".into(),
                Some("expired") => "canceled".into(),
                _ => state,
            };
            if let Some(parts) = row.get("promptParts").and_then(Value::as_str)
                && let Ok(parts) = serde_json::from_str::<Vec<(String, Value)>>(parts)
            {
                let prompt = parts
                    .into_iter()
                    .map(|part| part.0)
                    .collect::<Vec<_>>()
                    .join("\n");
                row.insert("prompt".into(), prompt.into());
            }
            row.insert("id".into(), id);
            row.insert("queue".into(), target.to_string().into());
            row.insert("status".into(), status);
            found.push(row);
        }
        if !more || last.is_none() || last == after || wanted.is_some() && !found.is_empty() {
            return Ok(found);
        }
        after = last;
    }
}

fn not_found() -> Value {
    json!({"status":"not-found","message":"You have no such agent request"})
}

/// Sends one of the requester's verbs. The reply is the call's receipt, with
/// the request's status afterwards, or null when that cannot be read.
async fn send(
    client: &mut Client,
    cli: &Cli,
    verb: &str,
    (id, queue): (Id, &Address),
    review: Confirmation<'_>,
) -> Result<Value> {
    let entity = queue.entity().cloned().ok_or("Missing queue instance")?;
    let target = at(queue, entity, vec![verb.into()])?;
    let args = json!({"requestId": hex::encode(id)});
    let mut reply = client.call(&target, args, event_id(cli)?, review).await?;
    let status = match queued(client, Some(queue), Some(id))
        .await
        .map(|mut r| r.pop())
    {
        Ok(Some(mut row)) => row.remove("status").unwrap_or_default(),
        Ok(None) => "removed".into(),
        Err(_) => Value::Null,
    };
    reply["request"] = json!({
        "id": hex::encode(id),
        "queue": queue.to_string(),
        "status": status,
    });
    Ok(reply)
}

pub async fn run(
    client: &mut Client,
    cli: &Cli,
    action: &Agent,
    review: Confirmation<'_>,
) -> Result<Value> {
    let request: &AgentRequest = match action {
        Agent::Ls { queue } => {
            let queue = queue.as_deref().map(instance).transpose()?;
            let mut rows = queued(client, queue.as_ref(), None).await?;
            for row in &mut rows {
                row.retain(|name, _| matches!(name.as_str(), "id" | "queue" | "status"));
            }
            return Ok(json!({"status":"found","requests":rows}));
        }
        Agent::Show(request) | Agent::Cancel(request) | Agent::Remove(request) => request,
    };
    let id: Id = fixed(&request.id)?;
    let queue = match &request.queue {
        Some(queue) => instance(queue)?,
        None => {
            let run = queued(client, None, Some(id)).await?.pop();
            match run.as_ref().and_then(|r| r["queue"].as_str()) {
                Some(queue) => instance(queue)?,
                None => return Ok(not_found()),
            }
        }
    };
    let Some(row) = queued(client, Some(&queue), Some(id)).await?.pop() else {
        return Ok(not_found());
    };
    match action {
        Agent::Cancel(_) => send(client, cli, "cancel-request", (id, &queue), review).await,
        Agent::Remove(_) => send(client, cli, "remove-request", (id, &queue), review).await,
        _ => Ok(json!({"status":"found","request":row})),
    }
}
