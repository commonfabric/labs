//! Lists, reads, cancels and removes the caller's own agent requests. The
//! home lists each request with its queue, and `--queue` names one directly.

use std::collections::BTreeMap;

use commonfabric_core_client::{
    Address, Client, ClientError, Confirmation, Entity, Id, Read, Result, TypedEdit, TypedValue,
    at, fixed, usage,
};
use commonfabric_core_identity::Kind;
use commonfabric_core_ir::plan::Text;
use serde_json::{Map, Value, json};

use crate::{
    address,
    args::{Agent, AgentRequest, Cli},
    event_id, keys,
};

type Row = Map<String, Value>;

/// The names of a stock view's record. Fields and cases are numbered in name
/// order, and a description names only the cases.
enum Shape {
    Scalar,
    Record(&'static [(&'static str, Shape)]),
    List(&'static [(&'static str, Shape)]),
    Case(&'static [&'static str]),
}
use Shape::{Case, List, Record, Scalar};

/// `agentRuns` in `patterns/system/home/main.tsx`.
const RUN: Shape = Record(&[
    ("queue", Scalar),
    ("requestId", Scalar),
    ("space", Scalar),
    (
        "status",
        Case(&["canceled", "claimed", "completed", "pending"]),
    ),
]);

/// `requests` in `patterns/system/harness-requests/main.tsx`.
const REQUEST: Shape = Record(&[
    ("claimant", Scalar),
    ("claimants", List(&[("at", Scalar), ("claimant", Scalar)])),
    ("claimedAt", Scalar),
    ("inputs", Scalar),
    ("leaseUntil", Scalar),
    (
        "milestone",
        Record(&[("message", Scalar), ("sequence", Scalar), ("time", Scalar)]),
    ),
    ("profile", Scalar),
    ("progress", Scalar),
    ("prompt", Scalar),
    ("promptParts", Scalar),
    ("readCeiling", Scalar),
    ("requestId", Scalar),
    ("requester", Scalar),
    ("result", Scalar),
    ("resultSchema", Scalar),
    ("status", Scalar),
    ("tools", Scalar),
]);

/// Names a projected value, or returns `None` for another layout.
fn named(value: TypedValue, shape: &Shape) -> Option<Value> {
    let record = |values: BTreeMap<u32, TypedValue>, fields: &[(&str, Shape)]| {
        values
            .into_iter()
            .map(|(id, value)| {
                let (name, shape) = fields.get(id as usize)?;
                Some(((*name).to_owned(), named(value, shape)?))
            })
            .collect::<Option<Row>>()
            .map(Value::from)
    };
    Some(match (value, shape) {
        (TypedValue::Record(values), Record(fields)) => record(values, fields)?,
        (TypedValue::Array(values), List(fields)) => values
            .into_iter()
            .map(|value| match value? {
                TypedValue::Record(values) => record(values, fields),
                _ => None,
            })
            .collect::<Option<Value>>()?,
        (TypedValue::Enum(tag), Case(names)) => (*names.get(tag as usize)?).into(),
        (TypedValue::Text(v), Scalar) => v.into(),
        (TypedValue::Bool(v), Scalar) => v.into(),
        (TypedValue::Number(v), Scalar) => v.into(),
        // A principal's stored form is its DID as an index key.
        (TypedValue::Opaque(v), Scalar) => {
            String::from_utf16(&Text::from_index_key(&v).ok()?.to_utf16())
                .ok()?
                .into()
        }
        (TypedValue::Utf16(v), Scalar) => String::from_utf16_lossy(&v).into(),
        _ => return None,
    })
}

/// Reads one window of `export`, with each row's ID and only column.
async fn window(
    client: &Client,
    base: &Address,
    export: &str,
    options: Read,
) -> std::result::Result<Vec<(Id, Option<TypedValue>)>, ClientError> {
    let entity = base.entity().cloned().unwrap_or(Entity::Root);
    let view = at(base, entity, vec![export.into()]).map_err(ClientError::classify)?;
    let delivery = client.read_typed(&view, options).await?;
    Ok(delivery
        .changes
        .into_values()
        .flatten()
        .filter_map(|edit| match edit {
            TypedEdit::Update(row) if row.support.is_none() => {
                Some((row.id, row.fields.into_iter().next().and_then(|f| f.value)))
            }
            _ => None,
        })
        .collect())
}

/// The requests the home lists, each with its queue's address.
async fn listed(client: &mut Client) -> Result<Vec<Row>> {
    let home = client.home_address()?;
    let root = at(&home, Entity::Root, vec![])?;
    let missing = || {
        usage(
            "Your home lists no agent requests. Run cf home setup, or name the queue with --queue",
        )
    };
    let rows = window(client, &root, "agentRuns", Read::default())
        .await
        .map_err(|e| match e {
            ClientError::NotFound(_) => missing().into(),
            e => Box::<dyn std::error::Error + Send + Sync>::from(e),
        })?;
    let mut runs = Vec::new();
    for (_, list) in rows {
        let Some(TypedValue::Array(list)) = list else {
            continue;
        };
        for run in list.into_iter().flatten() {
            let run = named(run, &RUN).ok_or("Unrecognized list of agent requests")?;
            let text = |name: &str| run[name].as_str().unwrap_or_default().to_owned();
            // Some runs in a home carry no queue address.
            let queue = match fixed(&text("queue")) {
                Ok(id) => {
                    let space =
                        Address::new(home.authority().clone(), Some(text("space")), None, vec![])?;
                    at(&space, Entity::Row(id), vec![])?.to_string().into()
                }
                Err(_) => Value::Null,
            };
            runs.push(Row::from_iter([
                ("id".into(), text("requestId").into()),
                ("queue".into(), queue),
                ("status".into(), text("status").into()),
            ]));
        }
    }
    Ok(runs)
}

/// Finds the caller's own requests in a queue, or only `wanted`.
async fn queued(client: &mut Client, queue: &Address, wanted: Option<Id>) -> Result<Vec<Row>> {
    let count = client.limits.window;
    let me = client.principal().to_string();
    let mut found = Vec::new();
    let mut after = None;
    loop {
        let options = Read {
            count: Some(count),
            after,
            ..Default::default()
        };
        let rows = window(client, queue, "requests", options).await?;
        let full = rows.len() as u32 >= count;
        let last = rows.last().map(|(id, _)| *id);
        for (_, row) in rows {
            // Members can read each other's public requests in a queue.
            let Some(Value::Object(mut row)) = row.and_then(|row| named(row, &REQUEST)) else {
                return Err("The instance is not a request queue".into());
            };
            let id = row.remove("requestId").unwrap_or_default();
            if row.remove("requester").as_ref().and_then(Value::as_str) != Some(&me)
                || wanted.is_some_and(|wanted| id != hex::encode(wanted))
            {
                continue;
            }
            row.insert("id".into(), id);
            row.insert("queue".into(), queue.to_string().into());
            found.push(row);
        }
        if !full || last == after || wanted.is_some() && !found.is_empty() {
            return Ok(found);
        }
        after = last;
    }
}

fn instance(text: &str) -> Result<Address> {
    let queue = address(text)?;
    if queue.space().is_none() || queue.entity().is_none() || !queue.tokens().is_empty() {
        return Err(usage("Expected the queue's instance address").into());
    }
    Ok(queue)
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
    let status = match queued(client, queue, Some(id)).await.map(|mut r| r.pop()) {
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
    // Such a session is the agent's, whose home and requests are its own.
    let links = keys::credentials(cli)?.chain.clone();
    if links.iter().any(|link| link.kind == Kind::ActsFor) {
        return Err(usage("A session with an acts-for delegation cannot use cf agent").into());
    }
    let request: &AgentRequest = match action {
        Agent::Ls { queue: None } => {
            return Ok(json!({"status":"found","requests":listed(client).await?}));
        }
        Agent::Ls { queue: Some(queue) } => {
            let rows = queued(client, &instance(queue)?, None).await?;
            let rows = rows.into_iter().map(|row| {
                row.into_iter()
                    .filter(|(name, _)| matches!(name.as_str(), "id" | "queue" | "status"))
                    .collect::<BTreeMap<_, _>>()
            });
            return Ok(json!({"status":"found","requests":rows.collect::<Vec<_>>()}));
        }
        Agent::Show(request) | Agent::Cancel(request) | Agent::Remove(request) => request,
    };
    let id: Id = fixed(&request.id)?;
    let queue = match &request.queue {
        Some(queue) => instance(queue)?,
        None => {
            let id = hex::encode(id);
            let run = listed(client).await?.into_iter().find(|r| r["id"] == id);
            match run.as_ref().and_then(|r| r["queue"].as_str()) {
                Some(queue) => instance(queue)?,
                None => return Ok(not_found()),
            }
        }
    };
    let Some(row) = queued(client, &queue, Some(id)).await?.pop() else {
        return Ok(not_found());
    };
    match action {
        Agent::Cancel(_) => send(client, cli, "cancel", (id, &queue), review).await,
        Agent::Remove(_) => send(client, cli, "remove", (id, &queue), review).await,
        _ => Ok(json!({"status":"found","request":row})),
    }
}
