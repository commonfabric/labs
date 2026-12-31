//! Profile-scoped, quoted skill resources and explicitly approved host
//! scripts. Ordinary scripts are files on read-only sandbox mounts.
//!
//! Two entries of the built-in `skills` provider let a model find skills on
//! a public registry. The entry with a `registry` searches it and acquires
//! from it, under the destination check. The entry with the same `acquired`
//! store lists and reads what the person acquired, and sends nothing.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod acquire;
mod registry;
mod remote;
mod script;
mod store;
#[cfg(test)]
mod tests;

use commonfabric_core_kernel::join_labels;
use harness_loop::{BoxFuture, Call, Fault, Opening, Provider};
use harness_records::{
    Boundary, CallId, Class, Content, DescribedTool, Digest, Disposition, EffectClass, Health,
    IngestSource, Label, ModelView, ProviderEntry, ProviderSource, RunsIn, SessionId, Source,
    SourceRead, Span, ToolDescriptor, ToolEffect, ToolName, ToolOutcome, TrustKind,
};
use registry::{Invocation, Pin, Registry};
use script::Scripts;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex, OnceLock},
};
pub use store::sweep;
use store::{Record, Resource, Store};

fn fault(message: &str) -> Fault {
    Fault {
        boundary: Boundary::Configuration,
        class: Class::configuration(),
        message: message.into(),
        detail: None,
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    #[serde(default)]
    roots: Vec<PathBuf>,
    #[serde(default)]
    pins: Vec<Pin>,
    #[serde(default)]
    host_scripts: BTreeMap<String, Digest>,
    /// The store of skills acquired from a registry.
    acquired: Option<String>,
}

/// The provider for an entry of the built-in `skills`.
pub fn provider(
    entry: &ProviderEntry,
    home: &Path,
    work: &Path,
    approvals: BTreeMap<String, Digest>,
) -> Result<Arc<dyn Provider>, Fault> {
    Ok(match &entry.source {
        ProviderSource::BuiltIn { settings, .. } if settings.contains_key("registry") => {
            Arc::new(acquire::Acquisition::new(entry, home, work)?)
        }
        _ => Arc::new(Skills::new(entry, home, work, approvals)?),
    })
}

/// The sessions that can read receipts without a person, and the guest
/// path of the public content.
struct Acquired {
    store: Store,
    sessions: Vec<SessionId>,
    guest: Option<String>,
}

impl Acquired {
    /// The latest readable acquisition of each skill. A version above
    /// the ceiling cannot displace a version the reader can see.
    fn skills(&self, person: Option<&str>, ceiling: &Label) -> (BTreeMap<String, Record>, bool) {
        let Ok((records, unreadable)) = self.store.catalog(&self.sessions, person) else {
            return (BTreeMap::new(), true);
        };
        let mut skills = BTreeMap::new();
        for record in records {
            let label = record.label.as_ref().unwrap_or(&self.store.mount_label);
            if commonfabric_core_kernel::within_ceiling(&label.0, &ceiling.0) {
                skills.insert(record.id.clone(), record);
            }
        }
        (skills, unreadable)
    }

    fn summary(&self, record: &Record) -> Value {
        record.summary(self.store.guest(record, self.guest.as_deref()))
    }
}

/// The label of a file as the registry's host sent it. It holds no
/// integrity that a reader could take for trust in the text.
fn ingested(record: &Record, path: &str, digest: &Digest, default: &Label) -> Option<Label> {
    let url = format!("{}/{path}", record.source);
    let mut origin = record.origin.clone();
    origin.origin = IngestSource::UrlFetch {
        url: url.clone(),
        final_url: url,
    };
    origin.value_digest = digest.clone();
    harness_loop::ingest(&origin, Some(record.label.as_ref().unwrap_or(default)))
}

/// A provider with one registry per opening. The operator's approvals are
/// separate from the model's profile and keyed by `skill:scripts/path`.
pub struct Skills {
    settings: Settings,
    home: PathBuf,
    work: PathBuf,
    label: Label,
    tools: Vec<ToolName>,
    registry: Mutex<Option<Arc<Registry>>>,
    store: Option<Store>,
    acquired: Mutex<Option<Arc<Acquired>>>,
    person: OnceLock<String>,
    scripts: Scripts,
}

fn descriptor(name: &ToolName) -> Option<DescribedTool> {
    let text = json!({"type":"string","minLength":1,"maxLength":1024});
    let (description, effect, properties, required) = match name.as_str() {
        "list_skills" => (
            "List the skills of this profile as quoted material.",
            ToolEffect::Read,
            json!({}),
            vec![],
        ),
        "read_skill_resource" => (
            "Read quoted skill material. Start with SKILL.md and read supporting files by relative path.",
            ToolEffect::Read,
            json!({"skill":text,"path":text,"maxBytes":{"type":"integer","minimum":1,"maximum":65536}}),
            vec!["skill", "path"],
        ),
        "run_skill_script" => (
            "Run an operator-approved Bash script outside the sandbox. Set check_only to verify approval without running it.",
            ToolEffect::ByInput,
            json!({"skill":text,"path":text,"check_only":{"type":"boolean"}}),
            vec!["skill", "path"],
        ),
        _ => return None,
    };
    Some(DescribedTool {
        sink: None,
        label: Some(Label::default()),
        descriptor: ToolDescriptor {
            name: name.clone(),
            title: name.to_string(),
            description: description.into(),
            input_schema: json!({"type":"object","properties":properties,"required":required,"additionalProperties":false}),
            effect,
            concurrent: effect == ToolEffect::Read,
            runs_in: RunsIn::Process,
            repeatable_for_ms: None,
            owes: vec![],
            references: vec![],
            view_bytes: Some(131072),
        },
    })
}

fn quoted(text: Option<String>, fields: Value) -> ToolOutcome {
    let mut out = ToolOutcome::of(Disposition::Ok);
    out.raw = Some(Content::Inline(json!({"text":text,"fields":fields})));
    out.view = Some(ModelView {
        text: text.into_iter().map(Span::Text).collect(),
        fields: Some(fields),
        ..Default::default()
    });
    out
}

/// The quoted text of one file, cut to what the call asked for.
fn resource(
    input: &Value,
    summary: Value,
    path: &str,
    bytes: &[u8],
    digest: &Digest,
    changed: bool,
) -> ToolOutcome {
    let max = input["maxBytes"].as_u64().unwrap_or(64000).min(65536) as usize;
    let text = std::str::from_utf8(bytes)
        .ok()
        .filter(|s| !s.contains('\0'));
    let visible = text.map(|s| s[..s.floor_char_boundary(max.min(s.len()))].to_owned());
    let fields = json!({
        "skill": summary, "path": path,
        "kind": registry::Skill::kind(path), "bytes": bytes.len(),
        "digest": digest, "changed": changed, "binary": text.is_none(),
        "truncated": text.is_some() && bytes.len() > max
    });
    let whole = text.is_some_and(|s| s.len() <= max);
    let mut out = quoted(visible, fields);
    out.sources = vec![SourceRead {
        source: Source::File {
            path: format!("{}/{path}", input["skill"].as_str().unwrap_or_default()),
            digest: digest.clone(),
        },
        whole,
    }];
    out
}

/// Joins `labels` into the outcome's. An outcome with material the kernel
/// accepts no origin for is refused, since nothing could label it.
fn labeled(mut outcome: ToolOutcome, labels: Vec<Option<Label>>) -> ToolOutcome {
    let mut joined = Label::default();
    for (index, label) in labels.into_iter().enumerate() {
        let Some(label) = label else {
            return refused();
        };
        joined = if index == 0 {
            label
        } else {
            Label(join_labels(&joined.0, &label.0))
        };
        outcome.label = Some(joined.clone());
    }
    outcome
}

fn missing() -> ToolOutcome {
    ToolOutcome::of(Disposition::Failed {
        class: Class::not_found(),
        correctable: true,
    })
}

fn refused() -> ToolOutcome {
    ToolOutcome::of(Disposition::Refused {
        class: Class::authority(),
    })
}

impl Skills {
    /// Checks the provider's settings. A pin names a registry directory,
    /// commit, skill name and digest of the sorted path-to-digest map.
    pub fn new(
        entry: &ProviderEntry,
        home: &Path,
        work: &Path,
        approvals: BTreeMap<String, Digest>,
    ) -> Result<Self, Fault> {
        let ProviderSource::BuiltIn { provider, settings } = &entry.source else {
            return Err(fault("Expected a built-in provider."));
        };
        if provider != "skills" || entry.trust != TrustKind::Mediator {
            return Err(fault("Skills must be a mediator."));
        }
        let settings: Settings = serde_json::from_value(Value::Object(settings.clone()))
            .map_err(|_| fault("Invalid skill settings."))?;
        if settings.roots.is_empty() && settings.pins.is_empty() && settings.acquired.is_none() {
            return Err(fault(
                "Skills require a root, a registry pin or a store of acquired skills.",
            ));
        }
        if !settings.pins.is_empty() && !entry.required {
            return Err(fault(
                "A profile with pinned skills must require the skills provider.",
            ));
        }
        if settings
            .host_scripts
            .iter()
            .any(|(name, digest)| approvals.get(name) != Some(digest))
        {
            return Err(fault(
                "The operator has not approved this host script digest.",
            ));
        }
        let label = entry.default_label.clone().unwrap_or_default();
        let store = settings
            .acquired
            .as_ref()
            .map(|name| Store::new(home, work, name, &label))
            .transpose()?;
        Ok(Self {
            settings,
            home: home.into(),
            work: work.into(),
            label,
            store,
            acquired: Default::default(),
            person: OnceLock::new(),
            tools: entry.tools.clone(),
            registry: Default::default(),
            scripts: Default::default(),
        })
    }

    /// The outcome of a call. Its label is that of the acquired text in it,
    /// if there is any.
    async fn perform(&self, registry: &Registry, call: Call<'_>) -> ToolOutcome {
        if !self.tools.contains(call.tool) {
            return refused();
        }
        if call.canceled.is_canceled() {
            return ToolOutcome::of(Disposition::Failed {
                class: Class::interrupted(),
                correctable: false,
            });
        }
        let person = self.person.get().map(String::as_str);
        let acquired = self.acquired.lock().unwrap().clone();
        if call.tool.as_str() == "list_skills" {
            let mut catalog = registry.catalog();
            let mut labels = Vec::new();
            if let Some(acquired) = &acquired {
                let (skills, unreadable) = acquired.skills(person, &call.context.ceiling);
                for record in skills.values() {
                    if record.invocation != Invocation::Explicit {
                        catalog["skills"]
                            .as_array_mut()
                            .unwrap()
                            .push(acquired.summary(record));
                    }
                    let digest = &record.files["SKILL.md"];
                    labels.push(ingested(
                        record,
                        "SKILL.md",
                        digest,
                        &acquired.store.mount_label,
                    ));
                }
                if unreadable {
                    catalog["diagnostics"]
                        .as_array_mut()
                        .unwrap()
                        .push("Unreadable record of an acquired skill.".into());
                }
            }
            return labeled(quoted(None, catalog), labels);
        }
        let (Some(name), Some(path)) = (call.input["skill"].as_str(), call.input["path"].as_str())
        else {
            return ToolOutcome::of(Disposition::Failed {
                class: Class::invalid(),
                correctable: true,
            });
        };
        // Only a registry's name for a skill holds a slash.
        if name.contains('/')
            && let Some(acquired) = &acquired
        {
            let (skills, unreadable) = acquired.skills(person, &call.context.ceiling);
            let Some(record) = skills.get(name) else {
                if unreadable {
                    return ToolOutcome::of(Disposition::Failed {
                        class: Class::fault(),
                        correctable: false,
                    });
                }
                return missing();
            };
            let limit = record.label.as_ref().unwrap_or(&acquired.store.mount_label);
            // Even the disposition can reveal which version was selected.
            let governed = |mut out: ToolOutcome| {
                out.view = Some(ModelView::default());
                labeled(out, vec![Some(limit.clone())])
            };
            if call.tool.as_str() != "read_skill_resource" {
                return governed(refused());
            }
            if !record.invocation.accepts(name, &call.context.evidence) {
                return governed(missing());
            }
            return match acquired.store.resource(record, path) {
                Resource::Missing => governed(missing()),
                Resource::Changed => governed(ToolOutcome::of(Disposition::Refused {
                    class: Class::new("changed").unwrap(),
                })),
                Resource::Bytes(bytes) => {
                    let digest = Digest::of(&bytes);
                    let summary = acquired.summary(record);
                    let label = ingested(record, path, &digest, &acquired.store.mount_label);
                    labeled(
                        resource(call.input, summary, path, &bytes, &digest, false),
                        vec![label],
                    )
                }
            };
        }
        let Some(skill) = registry.skills.get(name) else {
            return missing();
        };
        if !skill.invocation.accepts(name, &call.context.evidence) {
            return missing();
        }
        let Some((bytes, changed)) = skill.resource(path) else {
            return refused();
        };
        let digest = Digest::of(&bytes);
        if call.tool.as_str() == "read_skill_resource" {
            let summary = skill.summary(name);
            return resource(call.input, summary, path, &bytes, &digest, changed);
        }
        if call.tool.as_str() != "run_skill_script"
            || !commonfabric_core_kernel::within_ceiling(&self.label.0, &call.context.ceiling.0)
            || changed
            || !skill.approved(path, &digest)
            || self.settings.host_scripts.get(&format!("{name}:{path}")) != Some(&digest)
            || !(bytes.starts_with(b"#!/bin/bash\n") || bytes.starts_with(b"#!/usr/bin/env bash\n"))
        {
            return refused();
        }
        if call.input["check_only"] == true {
            return quoted(None, json!({"approved":true,"digest":digest}));
        }
        match self
            .scripts
            .run(
                call.context.call.clone(),
                call.canceled.clone(),
                call.context.deadline,
                bytes,
            )
            .await
        {
            Ok(output) => quoted(Some(output), json!({"digest":digest})),
            Err(class) => ToolOutcome::of(Disposition::Failed {
                class,
                correctable: false,
            }),
        }
    }
}

impl Provider for Skills {
    fn open<'a>(
        &'a self,
        opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            let registry = Registry::discover(
                &self.settings,
                opening.profile,
                &self.home,
                &self.work,
                &self.label,
            )?;
            let acquired = match &self.store {
                Some(store) => Some(Arc::new(Acquired {
                    guest: registry::guest(
                        &store.content(),
                        &store.root,
                        opening.profile,
                        &store.mount_label,
                    )?,
                    sessions: std::iter::once(opening.session)
                        .chain(opening.parent.map(|parent| &parent.session))
                        .cloned()
                        .collect(),
                    store: store.clone(),
                })),
                None => None,
            };
            *self.acquired.lock().unwrap() = acquired;
            *self.registry.lock().unwrap() = Some(Arc::new(registry));
            Ok(self.tools.iter().filter_map(descriptor).collect())
        })
    }

    fn bind_person(&self, issuer: &str) {
        self.person
            .set(issuer.to_owned())
            .expect("The session binds its person once");
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async {
            Health {
                reachable: self.registry.lock().unwrap().is_some(),
                detail: None,
            }
        })
    }

    fn authority(&self) -> Option<String> {
        Some(
            if !self.settings.host_scripts.is_empty()
                && self.tools.iter().any(|t| t.as_str() == "run_skill_script")
            {
                "Read configured skills and run operator-pinned local Bash scripts on the host."
            } else {
                "Read configured skills on the host."
            }
            .into(),
        )
    }

    fn effect_of(&self, tool: &ToolName, input: &Value) -> EffectClass {
        if tool.as_str() == "run_skill_script" && input["check_only"] != true {
            EffectClass::External
        } else {
            EffectClass::Read
        }
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            let registry = self
                .registry
                .lock()
                .unwrap()
                .clone()
                .ok_or_else(|| fault("The skills provider is closed."))?;
            let conversation = &call.context.conversation;
            let reads = call.tool.as_str() == "read_skill_resource";
            let mut outcome = self.perform(&registry, call).await;
            // Acquired text takes no integrity from this entry's label. One
            // file keeps the fact of its own ingest, and a listing mixes
            // material that shares no such fact.
            let ingested = outcome.label.take();
            let mut label = join_labels(&self.label.0, &conversation.0);
            if let Some(ingested) = ingested {
                label = join_labels(&label, &ingested.0);
                if reads {
                    label.integrity = ingested.0.integrity;
                }
            }
            outcome.label = Some(Label(label));
            Ok(outcome)
        })
    }

    fn outcome<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>> {
        Box::pin(async { Ok(None) })
    }

    fn settled<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async { Err(fault("Skill calls never return pending.")) })
    }

    fn cancel<'a>(&'a self, id: &'a CallId) -> BoxFuture<'a, ()> {
        Box::pin(self.scripts.cancel(Some(id)))
    }

    fn owns_processes(&self) -> bool {
        true
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            self.registry.lock().unwrap().take();
            self.acquired.lock().unwrap().take();
            self.scripts.cancel(None).await
        })
    }
}
