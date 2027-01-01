//! The harness's runsc provider (TOOL-21 through TOOL-26).

#![cfg(not(target_arch = "wasm32"))]

mod cfc;
mod driver;
mod mounts;
mod runtime;
mod tools;

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};

use harness_loop::{BoxFuture, Call, Canceled, Fault, Opening, Provider};
use harness_records::{
    Boundary, CallId, Class, DescribedTool, EffectClass, Health, Label, NetworkPosture,
    ProviderEntry, ProviderSource, SnapshotProfile, ToolName, ToolOutcome, TrustKind,
};
use serde::Deserialize;
use serde_json::Value;

use driver::Driver;
use mounts::Mounts;
use runtime::Runtime;
use tools::{Request, refused};

fn config(message: &str) -> Fault {
    Fault {
        boundary: Boundary::Configuration,
        class: Class::configuration(),
        message: message.into(),
        detail: None,
    }
}

fn fault(detail: impl std::fmt::Display) -> Fault {
    Fault {
        boundary: Boundary::Sandbox,
        class: Class::fault(),
        message: "The sandbox could not run the call.".into(),
        detail: Some(detail.to_string()),
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Settings {
    runtime: String,
    #[serde(default)]
    hidden: Vec<String>,
}

impl Settings {
    /// Checks the runtime and trust required for a sandbox entry.
    fn parse<S>(entry: &ProviderEntry<S>) -> Result<Self, Fault> {
        let ProviderSource::BuiltIn { settings, .. } = &entry.source else {
            return Err(config("Expected a built-in sandbox."));
        };
        let settings: Settings = serde_json::from_value(Value::Object(settings.clone()))
            .map_err(|_| config("The sandbox settings must name runtime runsc."))?;
        if settings.runtime != "runsc" || entry.trust != TrustKind::Mediator {
            return Err(config("The sandbox must name runsc and be a mediator."));
        }
        Ok(settings)
    }
}

/// Each sandbox provider independently exposes the profile's mounts.
fn sandboxes(profile: &SnapshotProfile) -> impl Iterator<Item = Result<Settings, Fault>> {
    profile
        .providers
        .iter()
        .filter_map(|entry| match &entry.source {
            ProviderSource::BuiltIn { provider, .. } if provider == "sandbox" => {
                Some(Settings::parse(entry))
            }
            _ => None,
        })
}

#[derive(Clone, Default)]
struct Flight {
    stop: Canceled,
    ended: Canceled,
}

#[derive(Default)]
struct Session {
    opened: Option<Arc<Opened>>,
    calls: BTreeMap<CallId, Flight>,
}

/// Health checks share the runtime while a call owns the driver.
struct Opened {
    runtime: Arc<Runtime>,
    driver: tokio::sync::Mutex<Driver>,
}

/// A new instance, with its own terminals, for each opened provider.
pub struct Sandbox {
    work: PathBuf,
    settings: Settings,
    session: Arc<Mutex<Session>>,
}

impl Sandbox {
    /// Checks that every child view masks the portion of its host tree
    /// hidden by the parent, even when the guest targets differ (TOOL-24).
    /// Returns the hidden host paths for checks on other providers.
    pub fn validate_child(
        parent: &SnapshotProfile,
        child: &SnapshotProfile,
    ) -> Result<Vec<PathBuf>, Fault> {
        let mut hidden = Vec::new();
        for settings in sandboxes(parent) {
            hidden.extend(mounts::masks(&parent.mounts, &settings?.hidden)?);
        }
        if hidden.is_empty() || child.mounts.is_empty() {
            return Ok(hidden);
        }
        let exposed = config("A child mount exposes a path hidden by its parent.");
        let mut required = Vec::new();
        for mount in &child.mounts {
            let source = Path::new(&mount.source).canonicalize().map_err(fault)?;
            for path in &hidden {
                if source.starts_with(path) {
                    return Err(exposed);
                }
                if path.starts_with(&source) {
                    required.push(path);
                }
            }
        }
        if required.is_empty() {
            return Ok(hidden);
        }
        let mut views = sandboxes(child).peekable();
        if views.peek().is_none() {
            return Err(exposed);
        }
        for settings in views {
            let masks = mounts::masks(&child.mounts, &settings?.hidden)?;
            if required
                .iter()
                .any(|path| !masks.iter().any(|mask| path.starts_with(mask)))
            {
                return Err(exposed);
            }
        }
        Ok(hidden)
    }

    /// Only the operator's environment selects executables and policy. The
    /// profile must name the driver, even where the host has only one.
    pub fn new(entry: &ProviderEntry, work: &Path) -> Result<Self, Fault> {
        let settings = Settings::parse(entry)?;
        Ok(Self {
            work: work.into(),
            settings,
            session: Default::default(),
        })
    }
}

/// Dropping an invoke future requests cancellation. The cleanup task
/// retains the driver until the launcher and container have both ended.
struct StopOnDrop(Canceled);

impl Drop for StopOnDrop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Provider for Sandbox {
    fn open<'a>(
        &'a self,
        opening: Opening<'a>,
    ) -> BoxFuture<'a, Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            let profile = opening.profile;
            let runtime = Runtime::new(&profile.network, opening.entry.destination.as_ref())?;
            let mounts = Mounts::open(profile, &self.work, &self.settings.hidden)?;
            let terminals = runtime.pasta.is_none()
                && matches!(
                    profile.enforcement,
                    harness_records::EnforcementMode::Disabled
                        | harness_records::EnforcementMode::Observe
                );
            let runtime = Arc::new(runtime);
            let network = !matches!(profile.network, NetworkPosture::None {});
            let driver = Driver::new(runtime.clone(), mounts, profile.enforcement, &self.work)?;
            self.session.lock().unwrap().opened = Some(Arc::new(Opened {
                runtime,
                driver: tokio::sync::Mutex::new(driver),
            }));
            Ok(opening
                .entry
                .tools
                .iter()
                .filter_map(|name| tools::describe(name, network, terminals))
                .collect())
        })
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async move {
            let opened = self.session.lock().unwrap().opened.clone();
            let detail = match opened {
                Some(opened) => opened.runtime.check().err().and_then(|error| error.detail),
                None => Some("The sandbox has not opened.".into()),
            };
            Health {
                reachable: detail.is_none(),
                detail,
            }
        })
    }

    fn authority(&self) -> Option<String> {
        None
    }

    fn effect_of(&self, tool: &ToolName, _: &Value) -> EffectClass {
        match tool.as_str() {
            "read_file" | "view_image" => EffectClass::Read,
            "bash" => EffectClass::External,
            _ => EffectClass::Change,
        }
    }

    fn call_inputs<'a>(
        &'a self,
        tool: &'a ToolName,
        input: &'a Value,
        context: &'a harness_records::CallContext,
    ) -> BoxFuture<'a, Result<Option<Label>, Fault>> {
        Box::pin(async move {
            let opened = self
                .session
                .lock()
                .unwrap()
                .opened
                .clone()
                .ok_or_else(|| fault("The sandbox is closed."))?;
            let driver = opened.driver.lock().await;
            Ok(Request::new(tool.as_str(), input, context, &driver.mounts)
                .map(|request| driver.inputs(&request)))
        })
    }

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            let flight = Flight::default();
            let opened = {
                let mut session = self.session.lock().unwrap();
                let opened = session
                    .opened
                    .clone()
                    .ok_or_else(|| fault("The sandbox is closed."))?;
                session
                    .calls
                    .insert(call.context.call.clone(), flight.clone());
                opened
            };
            let _cancel = StopOnDrop(flight.stop.clone());
            let context = call.context.clone();
            let tool = call.tool.to_string();
            let session = self.session.clone();
            let canceled = call.canceled.clone();
            let input = call.input.clone();
            let result = tokio::spawn(async move {
                let id = context.call.clone();
                let run = async {
                    let mut driver = tokio::select! {
                        biased;
                        () = flight.stop.canceled() => return Err(fault("Sandbox call canceled.")),
                        driver = opened.driver.lock() => driver,
                    };
                    if flight.stop.is_canceled() {
                        return Err(fault("Sandbox call canceled."));
                    }
                    let Some(request) = Request::new(&tool, &input, &context, &driver.mounts)
                    else {
                        return Ok(None);
                    };
                    driver.run(request, context, &tool, &flight.stop).await
                };
                tokio::pin!(run);
                let result = tokio::select! {
                    biased;
                    () = canceled.canceled() => {flight.stop.cancel();run.await},
                    result = &mut run => result,
                };
                session.lock().unwrap().calls.remove(&id);
                flight.ended.cancel();
                result
            })
            .await
            .map_err(fault)??;
            match result {
                Some(output) => output.outcome(call).await,
                None => Ok(refused(
                    "The path or terminal is unavailable under this profile.",
                )),
            }
        })
    }

    fn outcome<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<Option<ToolOutcome>, Fault>> {
        Box::pin(async { Ok(None) })
    }

    fn settled<'a>(&'a self, _: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async { Err(fault("Sandbox calls never return pending.")) })
    }

    fn cancel<'a>(&'a self, id: &'a CallId) -> BoxFuture<'a, ()> {
        Box::pin(async move {
            let flight = self.session.lock().unwrap().calls.get(id).cloned();
            if let Some(flight) = flight {
                flight.stop.cancel();
                flight.ended.canceled().await;
            }
        })
    }

    fn owns_processes(&self) -> bool {
        true
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async move {
            let session = std::mem::take(&mut *self.session.lock().unwrap());
            for flight in session.calls.values() {
                flight.stop.cancel();
            }
            for flight in session.calls.values() {
                flight.ended.canceled().await;
            }
            if let Some(opened) = session.opened {
                opened.driver.lock().await.close().await;
            }
        })
    }
}

#[cfg(test)]
mod tests;
