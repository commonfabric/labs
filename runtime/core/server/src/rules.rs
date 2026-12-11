//! Source-durable delivery for explicitly authorized public fixture rules.

use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};

use commonfabric_core_store::public_feed::Change;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::{App, Event, Failure, Result};

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Rule {
    pub(crate) source: String,
    pub(crate) source_actor: String,
    pub(crate) source_workload: String,
    pub(crate) source_action: String,
    pub(crate) target: String,
    pub(crate) target_actor: String,
    pub(crate) target_workload: String,
    pub(crate) target_action: String,
    /// Target input names mapped to explicit public source argument names.
    pub(crate) fields: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) remote: Option<String>,
}

impl Rule {
    pub(crate) fn validate(&self, spaces: &[String]) -> bool {
        spaces.contains(&self.source)
            && match &self.remote {
                Some(link) => {
                    crate::directory::valid_name(link) && crate::directory::valid_name(&self.target)
                }
                None => self.source != self.target && spaces.contains(&self.target),
            }
            && uuid::Uuid::parse_str(&self.source_actor).is_ok()
            && uuid::Uuid::parse_str(&self.target_actor).is_ok()
            && self.fields.len() <= 16
            && [
                self.source_workload.as_str(),
                self.target_workload.as_str(),
                self.source_action.as_str(),
                self.target_action.as_str(),
            ]
            .into_iter()
            .chain(
                self.fields
                    .iter()
                    .flat_map(|(key, value)| [key.as_str(), value.as_str()]),
            )
            .all(|field| {
                !field.is_empty()
                    && field.len() <= 64
                    && field
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || c == b'_')
            })
    }

    pub(crate) fn digest(&self) -> Result<String> {
        Ok(crate::store::hash(&serde_json::to_vec(self)?))
    }

    pub(crate) fn arguments(&self, source: &Value) -> Option<Value> {
        let args: Option<serde_json::Map<String, Value>> = self
            .fields
            .iter()
            .map(|(target, field)| {
                let value = source.get(field)?;
                (value.is_string() || value.is_boolean() || value.is_i64())
                    .then(|| (target.clone(), value.clone()))
            })
            .collect();
        let args = Value::Object(args?);
        (serde_json::to_vec(&args).ok()?.len() <= 32 * 1024).then_some(args)
    }

    fn event(&self, delivery: &Change) -> Result<Event> {
        Ok(Event {
            id: uuid::Uuid::new_v4(),
            workload: self.target_workload.clone(),
            action: self.target_action.clone(),
            args: serde_json::from_slice(&delivery.payload)?,
            instance: None,
        })
    }
}

struct Worker {
    operations: BTreeSet<String>,
    removed: bool,
}

pub(crate) fn start(apps: &BTreeMap<String, App>, rules: &[Rule]) -> Result<()> {
    let targets = Arc::new(apps.clone());
    let mut sources = BTreeMap::<String, BTreeMap<String, Rule>>::new();
    for rule in rules {
        sources
            .entry(rule.source.clone())
            .or_default()
            .insert(rule.digest()?, rule.clone());
    }
    let mut workers = Vec::new();
    for (name, rules) in sources {
        let source = targets
            .get(&name)
            .ok_or_else(|| Failure::new(500, "Unknown rule source"))?;
        // Link aliases for the same authenticated peer and target share one
        // ordered worker. Each worker backs off without holding the writer.
        let mut destinations = BTreeMap::<(Option<&str>, &str), BTreeSet<String>>::new();
        for (operation, rule) in &rules {
            let peer = if let Some(link) = &rule.remote {
                Some(
                    source
                        .peers
                        .as_ref()
                        .and_then(|peers| peers.rule_peer(&name, link))
                        .ok_or_else(|| Failure::new(500, "Unknown remote rule link"))?,
                )
            } else {
                None
            };
            destinations
                .entry((peer, &rule.target))
                .or_default()
                .insert(operation.clone());
        }
        let mut routes: Vec<Worker> = destinations
            .into_values()
            .map(|operations| Worker {
                operations,
                removed: false,
            })
            .collect();
        routes.push(Worker {
            operations: rules.keys().cloned().collect(),
            removed: true,
        });
        let rules = Arc::new(rules);
        workers.extend(
            routes
                .into_iter()
                .map(|route| (source.clone(), rules.clone(), route)),
        );
    }
    for (source, rules, worker) in workers {
        let targets = targets.clone();
        let worker = Arc::new(worker);
        tokio::spawn(async move {
            let mut notice = source.db.observe_public_commits();
            loop {
                if let Err(error) = drain(&source, &targets, &rules, &worker).await {
                    eprintln!("Public rule delivery deferred: {}", error.message);
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
                if matches!(
                    notice.recv().await,
                    Err(tokio::sync::broadcast::error::RecvError::Closed)
                ) {
                    return;
                }
            }
        });
    }
    Ok(())
}

async fn drain(
    source: &App,
    targets: &BTreeMap<String, App>,
    rules: &BTreeMap<String, Rule>,
    worker: &Arc<Worker>,
) -> Result<()> {
    loop {
        let worker = worker.clone();
        let Some(pending) = source
            .with_store(move |store| store.pending_public_rule(&worker.operations, worker.removed))
            .await?
        else {
            return Ok(());
        };
        let delivery = pending.delivery;
        let result = if let Some(rule) = rules
            .get(&delivery.operation)
            .filter(|rule| rule.target == delivery.target && rule.target_actor == delivery.actor)
        {
            if let Some(link) = &rule.remote {
                match pending.generation {
                    Some((staged, current)) if staged == current => {
                        source
                            .peers
                            .as_ref()
                            .ok_or_else(|| Failure::new(503, "Remote rule peer unavailable"))?
                            .deliver_public_rule(&source.space_name, link, staged, &delivery, rule)
                            .await?
                    }
                    Some(_) => {
                        json!({"status":409,"reply":{"ok":false,"error":{"code":"source_generation_changed"}}})
                    }
                    None => return Err(Failure::new(500, "Missing remote rule generation")),
                }
            } else {
                let target = targets
                    .get(&rule.target)
                    .ok_or_else(|| Failure::new(500, "Unknown rule target"))?;
                let event = rule.event(&delivery)?;
                let turn = target
                    .sequencer
                    .submit_public_rule(event, delivery.clone())
                    .await?;
                json!({"status":turn.status, "reply":turn.reply})
            }
        } else {
            json!({"status":403,"reply":{"ok":false,"error":{"code":"refused"}}})
        };
        source
            .with_store(move |store| {
                store.ack_public_rule(&delivery, &serde_json::to_vec(&result)?)
            })
            .await?;
    }
}
