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
    Boundary, CallId, Class, DescribedTool, EffectClass, Health, NetworkPosture, ProviderEntry,
    ProviderSource, ToolName, ToolOutcome, TrustKind,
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

#[derive(Clone, Default)]
struct Flight {
    stop: Canceled,
    ended: Canceled,
}

#[derive(Default)]
struct Session {
    driver: Option<Arc<tokio::sync::Mutex<Driver>>>,
    calls: BTreeMap<CallId, Flight>,
}

/// A new instance, with its own terminals, for each opened provider.
pub struct Sandbox {
    work: PathBuf,
    settings: Settings,
    session: Arc<Mutex<Session>>,
}

impl Sandbox {
    /// Only the operator's environment selects executables and policy. The
    /// profile must name the driver, even where the host has only one.
    pub fn new(entry: &ProviderEntry, work: &Path) -> Result<Self, Fault> {
        let ProviderSource::BuiltIn { settings, .. } = &entry.source else {
            return Err(config("Expected a built-in sandbox."));
        };
        let settings: Settings = serde_json::from_value(Value::Object(settings.clone()))
            .map_err(|_| config("The sandbox settings must name runtime runsc."))?;
        if settings.runtime != "runsc" || entry.trust != TrustKind::Mediator {
            return Err(config("The sandbox must name runsc and be a mediator."));
        }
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
            let driver = Driver::new(runtime, mounts, profile.enforcement, &self.work)?;
            self.session.lock().unwrap().driver = Some(Arc::new(tokio::sync::Mutex::new(driver)));
            let network = !matches!(profile.network, NetworkPosture::None {});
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
            let driver = self.session.lock().unwrap().driver.clone();
            let detail = match driver {
                Some(driver) => driver
                    .lock()
                    .await
                    .runtime
                    .check()
                    .err()
                    .and_then(|error| error.detail),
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

    fn invoke<'a>(&'a self, call: Call<'a>) -> BoxFuture<'a, Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            let flight = Flight::default();
            let driver = {
                let mut session = self.session.lock().unwrap();
                let driver = session
                    .driver
                    .clone()
                    .ok_or_else(|| fault("The sandbox is closed."))?;
                session
                    .calls
                    .insert(call.context.call.clone(), flight.clone());
                driver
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
                    let mut driver = driver.lock().await;
                    if flight.stop.is_canceled() {
                        return Ok(None);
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
            if let Some(driver) = session.driver {
                driver.lock().await.close().await;
            }
        })
    }
}
