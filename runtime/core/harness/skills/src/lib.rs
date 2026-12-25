//! Profile-scoped, quoted skill resources and explicitly approved host
//! scripts. Ordinary scripts are files on read-only sandbox mounts.

#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

mod registry;
mod script;

use commonfabric_core_kernel::join_labels;
use harness_loop::{BoxFuture, Call, Fault, Opening, Provider};
use harness_records::{
    Boundary, CallId, Class, Content, DescribedTool, Digest, Disposition, EffectClass, Health,
    Label, ModelView, ProviderEntry, ProviderSource, RunsIn, Source, SourceRead, Span,
    ToolDescriptor, ToolEffect, ToolName, ToolOutcome, TrustKind,
};
use registry::{Pin, Registry};
use script::Scripts;
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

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
        if settings.roots.is_empty() && settings.pins.is_empty() {
            return Err(fault("Skills require a root or registry pin."));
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
        Ok(Self {
            settings,
            home: home.into(),
            work: work.into(),
            label: entry.default_label.clone().unwrap_or_default(),
            tools: entry.tools.clone(),
            registry: Default::default(),
            scripts: Default::default(),
        })
    }

    async fn perform(&self, registry: &Registry, call: Call<'_>) -> ToolOutcome {
        if !self.tools.contains(call.tool) || call.canceled.is_canceled() {
            return refused();
        }
        if call.tool.as_str() == "list_skills" {
            return quoted(None, registry.catalog());
        }
        let (Some(name), Some(path)) = (call.input["skill"].as_str(), call.input["path"].as_str())
        else {
            return refused();
        };
        let Some(skill) = registry.skills.get(name) else {
            return refused();
        };
        let Some((bytes, changed)) = skill.resource(path) else {
            return refused();
        };
        let digest = Digest::of(&bytes);
        if call.tool.as_str() == "read_skill_resource" {
            let max = call.input["maxBytes"].as_u64().unwrap_or(64000).min(65536) as usize;
            let text = std::str::from_utf8(&bytes)
                .ok()
                .filter(|s| !s.contains('\0'));
            let visible = text.map(|s| s[..s.floor_char_boundary(max.min(s.len()))].to_owned());
            let fields = json!({
                "skill": skill.summary(name), "path": path,
                "kind": registry::Skill::kind(path), "bytes": bytes.len(),
                "digest": digest, "changed": changed, "binary": text.is_none(),
                "truncated": text.is_some() && bytes.len() > max
            });
            let mut out = quoted(visible, fields);
            out.sources = vec![SourceRead {
                source: Source::File {
                    path: format!("{name}/{path}"),
                    digest,
                },
                whole: text.is_some_and(|s| s.len() <= max),
            }];
            return out;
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
            *self.registry.lock().unwrap() = Some(Arc::new(registry));
            Ok(self.tools.iter().filter_map(descriptor).collect())
        })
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
            let mut outcome = self.perform(&registry, call).await;
            outcome.label = Some(Label(join_labels(
                &self.label.0,
                &call.context.conversation.0,
            )));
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
            self.scripts.cancel(None).await
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_loop::{Canceled, Files, Progress};
    use harness_records::{CallContext, FileRef, SnapshotProfile, Timestamp};
    use std::fs;

    /// The files and the progress of a call that uses neither.
    struct Unused;

    impl Files for Unused {
        fn put(&self, _: Vec<u8>, _: Option<String>) -> BoxFuture<'_, Result<FileRef, Fault>> {
            unreachable!()
        }

        fn read(&self, _: &Digest) -> Result<Vec<u8>, Fault> {
            unreachable!()
        }
    }

    impl Progress for Unused {
        fn report(&self, _: &str) {
            unreachable!()
        }
    }

    #[tokio::test]
    async fn t_tool_18_a_resource_names_its_file_and_whether_all_of_it_is_shown() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let [home, work, skill] = ["home", "work", "skills/starter"].map(|name| base.join(name));
        for path in [&home, &work, &skill] {
            fs::create_dir_all(path).unwrap();
        }
        let text = "---\nname: starter\ndescription: Feed the starter\n---\nFeed it at noon.";
        fs::write(skill.join("SKILL.md"), text).unwrap();
        fs::write(skill.join("photo.png"), [0xff, 0, 1]).unwrap();
        let entry: ProviderEntry = serde_json::from_value(json!({
            "name": "skills", "trust": "mediator", "required": true,
            "tools": ["read_skill_resource"],
            "source": {"built_in": {"provider": "skills", "settings": {"roots": [base.join("skills")]}}},
        }))
        .unwrap();
        let skills = Skills::new(&entry, &home, &work, BTreeMap::new()).unwrap();
        let mut profile: SnapshotProfile =
            serde_json::from_str(include_str!("../../kit/scenarios/profiles/child.json")).unwrap();
        profile.skills = vec!["starter".into()];
        profile.providers.clear();
        profile.mounts.clear();
        let registry =
            Registry::discover(&skills.settings, &profile, &home, &work, &skills.label).unwrap();
        let context = CallContext {
            call: "read".into(),
            session: "baker".into(),
            run: "morning".into(),
            ceiling: Label::default(),
            conversation: Label::default(),
            evidence: vec![],
            delegate: None,
            deadline: Timestamp(u64::MAX),
        };

        for (path, max, whole) in [
            ("SKILL.md", text.len(), true),
            ("SKILL.md", text.len() - 1, false),
            // The model is told that the file is binary, and is not shown it.
            ("photo.png", 64, false),
        ] {
            let call = Call {
                observations: None,
                context: &context,
                ifc: None,
                tool: &ToolName::new("read_skill_resource").unwrap(),
                input: &json!({"skill": "starter", "path": path, "maxBytes": max}),
                references: &[],
                canceled: &Canceled::new(),
                files: &Unused,
                progress: &Unused,
            };
            let outcome = skills.perform(&registry, call).await;
            let read = SourceRead {
                source: Source::File {
                    path: format!("starter/{path}"),
                    digest: Digest::of(&fs::read(skill.join(path)).unwrap()),
                },
                whole,
            };
            assert_eq!(outcome.sources, [read], "{path} at {max} bytes");
        }
    }
}
