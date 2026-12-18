//! A line-oriented transport for clients that keep several views open.

use commonfabric_core_client::{Client, Failure, Result, fixed, usage};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{self, BufRead, Write},
};
use tokio::{sync::mpsc, task::JoinHandle};

use crate::{View, address, view};

fn send(id: u64, reply: Value) -> Result<()> {
    let mut out = io::stdout().lock();
    writeln!(out, "{}", json!({"id":id,"reply":reply}))?;
    out.flush()?;
    Ok(())
}

async fn request(mut client: Client, id: u64, message: Value, pin: Option<&Value>) -> Result<()> {
    let field = |name: &str| {
        message[name]
            .as_str()
            .ok_or_else(|| usage("Expected a string field"))
    };
    let reply = match field("op")? {
        "outcome" => client.outcome(fixed(field("event")?)?).await?,
        "gesture" if cfg!(feature = "native-lab") => {
            let pin = pin.ok_or("Missing host pins")?;
            client
                .mounted_gesture(
                    &address(field("address")?)?,
                    fixed(field("event")?)?,
                    &message["review"],
                    pin,
                )
                .await?
        }
        "call" => {
            let target = address(field("address")?)?;
            let event = fixed(field("event")?)?;
            // Standard input carries more requests and cannot supply human consent.
            client
                .call(&target, message["args"].clone(), event, &mut |_| Ok(false))
                .await?
        }
        op @ ("read" | "follow") => {
            let v = View {
                address: field("address")?.to_owned(),
                parameters: message
                    .get("parameters")
                    .map(|_| field("parameters").map(str::to_owned))
                    .transpose()?,
                projection: None,
                count: message
                    .get("count")
                    .map(|n| serde_json::from_value(n.clone()))
                    .transpose()?,
                after: message
                    .get("after")
                    .map(|_| field("after").map(str::to_owned))
                    .transpose()?,
            };
            let target = address(&v.address)?;
            if op == "follow" {
                return client
                    .follow(&target, view(&v)?, |value| send(id, value))
                    .await;
            }
            client.read(&target, view(&v)?).await?
        }
        _ => return Err(usage("Unknown session operation").into()),
    };
    send(id, reply)
}

pub(super) async fn run(mut client: Client) -> Result<Value> {
    // A reconnect would leave sibling subscriptions on the previous lease.
    client.manual_recovery();
    let pins: Option<Value> = if cfg!(feature = "native-lab") {
        std::env::var_os("CF_NATIVE_SHELL")
            .map(|file| -> Result<Value> { Ok(serde_json::from_slice(&std::fs::read(file)?)?) })
            .transpose()?
    } else {
        None
    };
    let (tx, mut rx) = mpsc::channel(16);
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            if tx.blocking_send(line).is_err() {
                break;
            }
        }
    });
    let mut tasks: HashMap<u64, (bool, JoinHandle<()>)> = HashMap::new();
    let mut last = 0;
    let result: Result<()> = async {
        while let Some(line) = rx.recv().await {
            let message: Value = serde_json::from_str(&line?)?;
            let id = message["id"]
                .as_u64()
                .ok_or_else(|| usage("Expected a request id"))?;
            tasks.retain(|_, (_, task)| !task.is_finished());
            if message["op"] == "cancel" {
                if let Some((true, task)) = tasks.get(&id) {
                    task.abort();
                }
                continue;
            }
            if id <= last {
                return Err(usage("Use increasing positive request IDs").into());
            }
            last = id;
            let live = message["op"] == "follow";
            let session = client.clone();
            let pin = pins
                .as_ref()
                .filter(|_| message["op"] == "gesture")
                .cloned();
            let task = tokio::task::spawn_local(async move {
                if let Err(error) = request(session, id, message, pin.as_ref()).await {
                    let reply = match error.downcast::<Failure>() {
                        Ok(failure) => failure.0,
                        Err(error) => json!({"status":"error","message":error.to_string()}),
                    };
                    let _ = send(id, reply);
                }
            });
            tasks.insert(id, (live, task));
        }
        Ok(())
    }
    .await;
    // End every subscription before waiting on any outstanding write.
    for (live, task) in tasks.values() {
        if *live {
            task.abort();
        }
    }
    let mut drained = Ok(());
    for (live, task) in tasks.into_values() {
        if !live {
            drained = drained.and(task.await);
        }
    }
    result?;
    drained?;
    Ok(Value::Null)
}
