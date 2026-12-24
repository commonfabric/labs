//! A delegated row client for one harness session. Only the deployment
//! receives the pattern source and mediates the effects of events.
//!
//! Configure the built-in `fabric` with trust `mediator` and mediator
//! `server`. Its settings name a `target` instance address, a pinned
//! `deployment` DID, an `identity` seed file, the ordered `delegation`
//! link files and a `journal` directory. The profile selects export names
//! and the `fabric_*` tools it wants to offer.

#![forbid(unsafe_code)]
#![cfg(not(target_arch = "wasm32"))]

mod catalog;
mod events;
mod proposals;
mod readers;
mod views;

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::PathBuf,
    sync::Arc,
};

use commonfabric_core_address::{Address, Entity, parse_lenient};
use commonfabric_core_client::{self as client, Client, ClientError, Credentials, Id, Journal};
use commonfabric_core_identity::{Delegation, MlDsa65Did, Scope, SigningKey, verify_chain};
use commonfabric_core_kernel::Atom;
use commonfabric_core_protocol::describe::{Described, Export, ExportKind};
use harness_loop::{BoxFuture, Call, Fault, Opening, Provider, Reference};
use harness_records::*;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use tokio::sync::Mutex;
use zeroize::Zeroizing;

use catalog::{Catalog, effect};
pub use readers::floor;
use readers::reads;

type Result<T> = client::Result<T>;

/// The identity and delegation are paths so the signing key and chain
/// stay out of the session snapshot and model context.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Settings {
    target: String,
    deployment: String,
    identity: PathBuf,
    delegation: Vec<PathBuf>,
    journal: PathBuf,
}

/// A profile's built-in `fabric` provider (TOOL-13).
pub struct Fabric {
    settings: Settings,
    engine: Mutex<Option<Engine>>,
}

struct Engine {
    client: Client,
    issuer: MlDsa65Did,
    delegate: Id,
    signer: String,
    scope: Scope,
    ceiling: Label,
    settings: Settings,
    bound: Vec<MlDsa65Did>,
    /// The label of what governs the outcome of the call in progress: the
    /// space it reads or changes, and the existence of the instance.
    governed: Label,
    /// A session with a public bound, for writes that need no floor.
    writer: Option<Client>,
    target: Address,
    catalog: Catalog,
    others: BTreeMap<String, Described>,
    run: Option<RunId>,
}

/// The server gives one answer for an instance that is absent and for one the
/// session may not see, so this names both.
const PRIVATE_SPACE: &str = "The Fabric instance does not exist, or not everyone can read its \
    space. A session with a public ceiling is shown nothing of such a space. To work there, name \
    the person in the profile's `ceiling` and in the gateway's `service` label.";

fn fault(class: Class, detail: impl ToString) -> Fault {
    Fault {
        boundary: Boundary::Mediator,
        class,
        message: "The Fabric session could not complete the request.".into(),
        detail: Some(detail.to_string()),
    }
}

fn authority_error(error: &(dyn std::error::Error + 'static)) -> bool {
    let reason = match error.downcast_ref::<ClientError>() {
        Some(
            ClientError::Unreachable(reason)
            | ClientError::Refused {
                class: Some(reason),
                ..
            },
        ) => Some(reason.as_str()),
        _ => error
            .downcast_ref::<client::Failure>()
            .and_then(|f| f.0["reason"].as_str()),
    };
    matches!(reason, Some("authentication" | "authority" | "expired"))
        || error.is::<commonfabric_core_identity::IdentityError>()
}

fn failure(error: Box<dyn std::error::Error + Send + Sync>) -> Fault {
    fault(
        if authority_error(&*error) {
            Class::authority()
        } else {
            Class::fault()
        },
        error,
    )
}

fn export(base: &Address, name: &str) -> Result<Address> {
    client::at(
        base,
        base.entity().ok_or("Missing instance")?.clone(),
        vec![name.into()],
    )
}

fn space(base: &Address) -> Result<Address> {
    client::at(base, Entity::SpaceInstance, vec![])
}

impl Fabric {
    /// Checks a built-in provider's settings before opening any connection.
    pub fn new(settings: &Map<String, Value>) -> std::result::Result<Self, Fault> {
        let settings =
            serde_json::from_value(Value::Object(settings.clone())).map_err(|_| Fault {
                boundary: Boundary::Configuration,
                class: Class::configuration(),
                message: "Invalid Fabric provider settings.".into(),
                detail: None,
            })?;
        Ok(Self {
            settings,
            engine: Mutex::new(None),
        })
    }

    async fn execute(
        &self,
        call: Call<'_>,
        phase: Phase,
    ) -> std::result::Result<Option<ToolOutcome>, Fault> {
        let mut guard = self.engine.lock().await;
        let engine = guard
            .as_mut()
            .ok_or_else(|| fault(Class::fault(), "Closed session"))?;
        if engine.run.as_ref() != Some(&call.context.run) {
            if !engine.client.is_connected() {
                engine
                    .client
                    .reconnect()
                    .await
                    .map_err(|e| failure(e.into()))?;
            }
            engine.run = Some(call.context.run.clone());
        }
        engine.governed = engine.known(call);
        let result = tokio::select! {
            result = engine.execute(call, phase) => result,
            () = call.canceled.canceled(), if phase == Phase::Invoke => return Ok(Some(events::pending(PendingOn::Provider, &engine.governed))),
        };
        match result {
            Ok(out) => Ok(out),
            Err(e) => {
                let Some(client::Failure(status)) = e.downcast_ref() else {
                    return Err(failure(e));
                };
                let class = match status["status"].as_str() {
                    Some("plan-changed") => {
                        return engine.changed(call).await.map(Some).map_err(failure);
                    }
                    Some("usage") => {
                        // The message is the client's or this provider's own.
                        // It names an argument or a type, and holds no address
                        // and no value.
                        let mut out = events::failed(Class::invalid(), true, &engine.governed);
                        let message = status["message"].as_str().unwrap_or_default();
                        let view = out.view.get_or_insert_default();
                        view.text.push(Span::Text(message.into()));
                        return Ok(Some(out));
                    }
                    Some("not-found") => Class::not_found(),
                    Some("refused") if status["reason"].is_null() => {
                        let class = status["class"]
                            .as_str()
                            .and_then(|s| Class::new(s).ok())
                            .unwrap_or_else(Class::not_found);
                        return Ok(Some(events::plain(
                            Disposition::Refused { class },
                            &engine.ceiling,
                        )));
                    }
                    _ => return Err(failure(e)),
                };
                Ok(Some(events::failed(class, true, &engine.ceiling)))
            }
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Invoke,
    Recover,
    Settle,
}

/// An authenticated, bounded acts-for session on a configured instance.
pub struct Delegated {
    pub client: Client,
    pub target: Address,
    pub issuer: MlDsa65Did,
    pub signer: String,
    delegate: Id,
    scope: Scope,
}

impl Settings {
    /// Whether a provider opens on the same deployment with this signing
    /// key and chain, independently of its target and journal.
    pub fn same_authority(&self, settings: &Map<String, Value>) -> bool {
        serde_json::from_value::<Self>(Value::Object(settings.clone())).is_ok_and(|other| {
            self.deployment == other.deployment
                && self.identity == other.identity
                && self.delegation == other.delegation
        })
    }

    /// Opens a client with a separate journal for each consumer. The scope
    /// signed at session opening is bounded even for a public ceiling.
    pub async fn connect(&self, ceiling: &Label, journal_name: &str) -> Result<Delegated> {
        self.open(reads(ceiling)?, journal_name).await
    }

    /// Reads the local configuration independently of the current validity
    /// of the delegation. Each connection verifies the chain at its own time.
    pub fn request_queue(&self, ceiling: &Label) -> Result<(String, String)> {
        let (target, credentials, _) = self.credentials(reads(ceiling)?)?;
        let issuer = credentials
            .chain
            .first()
            .ok_or("Missing delegation")?
            .issuer
            .to_string();
        Journal(self.journal.clone()).prepare()?;
        Ok((target.to_string(), issuer))
    }

    fn credentials(&self, bound: Vec<MlDsa65Did>) -> Result<(Address, Credentials, Scope)> {
        let target = parse_lenient(&self.target, None)?;
        if target.entity().is_none() || !target.tokens().is_empty() || target.space().is_none() {
            return Err("Expected a Fabric instance address".into());
        }
        let key = Zeroizing::new(fs::read(&self.identity)?);
        let seed = Zeroizing::new(if key.len() == 32 {
            key.as_slice().try_into()?
        } else {
            client::fixed(std::str::from_utf8(&key)?.trim())?
        });
        let signer = SigningKey::from_seed(&seed);
        let chain = self
            .delegation
            .iter()
            .map(|p| Ok(Delegation::decode(&fs::read(p)?)?))
            .collect::<Result<Vec<_>>>()?;
        let mut scope = chain.last().ok_or("Missing delegation")?.scope.clone();
        scope.reads = Some(bound);
        scope.further = false;
        let credentials = Credentials {
            signer,
            chain,
            scope: Some(scope.clone()),
            deployment: Some(self.deployment.parse()?),
        };
        Ok((target, credentials, scope))
    }

    async fn open(&self, bound: Vec<MlDsa65Did>, journal_name: &str) -> Result<Delegated> {
        let (target, credentials, scope) = self.credentials(bound)?;
        let actor = verify_chain(
            &credentials.chain,
            credentials.signer.did(),
            Some(&scope),
            client::now(),
            |_| false,
        )?;
        if !actor.acts_for || !scope.spaces.contains(&target.space().unwrap().parse()?) {
            return Err(commonfabric_core_identity::IdentityError::InvalidDelegation.into());
        }
        let key_id = credentials.signer.did().to_string();
        let journal = Journal(
            self.journal
                .join(Digest::of(journal_name.as_bytes()).as_str()),
        );
        let scheme = match target.authority().host() {
            "localhost" | "127.0.0.1" | "[::1]" => "ws",
            _ => "wss",
        };
        let mut client = Client::connect(
            &format!("{scheme}://{}", target.authority()),
            Arc::new(credentials),
            journal,
            None,
        )
        .await?;
        client.manual_recovery();
        Ok(Delegated {
            client,
            target,
            scope,
            issuer: actor.issuer,
            delegate: actor.principal.digest(),
            signer: key_id,
        })
    }
}

impl Engine {
    async fn connect(
        settings: &Settings,
        opening: Opening<'_>,
        bound: Vec<MlDsa65Did>,
    ) -> Result<Self> {
        let ceiling = opening.profile.ceiling.clone();
        let Delegated {
            mut client,
            target,
            scope,
            issuer,
            delegate,
            signer,
        } = settings
            .open(bound.clone(), opening.session.as_str())
            .await?;
        let governed = readers::label_of(&mut client, &bound, &target, &issuer).await?;
        let catalog = Catalog::open(&mut client, &target, &scope, &governed).await?;
        Ok(Self {
            settings: settings.clone(),
            bound,
            governed,
            writer: None,
            client,
            scope,
            issuer,
            delegate,
            signer,
            ceiling,
            target,
            catalog,
            others: BTreeMap::new(),
            run: None,
        })
    }
}

impl Provider for Fabric {
    fn open<'a>(
        &'a self,
        opening: Opening<'a>,
    ) -> BoxFuture<'a, std::result::Result<Vec<DescribedTool>, Fault>> {
        Box::pin(async move {
            if opening.entry.trust != TrustKind::Mediator
                || opening.entry.mediator.as_deref() != Some("server")
            {
                return Err(fault(
                    Class::configuration(),
                    "Fabric requires the server mediator",
                ));
            }
            let bound = reads(&opening.profile.ceiling).map_err(|e| Fault {
                boundary: Boundary::Configuration,
                class: Class::configuration(),
                message: "The Fabric session cannot express this read ceiling.".into(),
                detail: Some(e.to_string()),
            })?;
            let public = bound.is_empty();
            let engine = Engine::connect(&self.settings, opening, bound)
                .await
                .map_err(|error| {
                    if public && readers::not_found(&*error) {
                        return Fault {
                            boundary: Boundary::Configuration,
                            class: Class::configuration(),
                            message: PRIVATE_SPACE.into(),
                            detail: Some(error.to_string()),
                        };
                    }
                    failure(error)
                })?;
            let tools = engine.catalog.tools.values().cloned().collect();
            *self.engine.lock().await = Some(engine);
            Ok(tools)
        })
    }

    fn health(&self) -> BoxFuture<'_, Health> {
        Box::pin(async {
            Health {
                reachable: self
                    .engine
                    .lock()
                    .await
                    .as_ref()
                    .is_some_and(|e| e.client.is_connected()),
                detail: None,
            }
        })
    }

    fn authority(&self) -> Option<String> {
        Some(format!("Delegated session at {}", self.settings.deployment))
    }

    fn effect_of(&self, _: &ToolName, input: &Value) -> EffectClass {
        self.engine
            .try_lock()
            .ok()
            .and_then(|g| {
                let d = g.as_ref()?.others.get(input["instance"].as_str()?)?;
                d.exports
                    .iter()
                    .find(|e| e.kind == ExportKind::Verb && e.name == input["verb"])
                    .map(|e| effect(e).widest())
            })
            .unwrap_or(EffectClass::External)
    }

    fn invoke<'a>(
        &'a self,
        call: Call<'a>,
    ) -> BoxFuture<'a, std::result::Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            self.execute(call, Phase::Invoke)
                .await?
                .ok_or_else(|| fault(Class::fault(), "Missing outcome"))
        })
    }

    fn outcome<'a>(
        &'a self,
        call: Call<'a>,
    ) -> BoxFuture<'a, std::result::Result<Option<ToolOutcome>, Fault>> {
        Box::pin(self.execute(call, Phase::Recover))
    }

    fn settled<'a>(
        &'a self,
        call: Call<'a>,
    ) -> BoxFuture<'a, std::result::Result<ToolOutcome, Fault>> {
        Box::pin(async move {
            self.execute(call, Phase::Settle)
                .await?
                .ok_or_else(|| fault(Class::unknown_effect(), "No journal entry"))
        })
    }

    fn cancel<'a>(&'a self, _: &'a CallId) -> BoxFuture<'a, ()> {
        // Dropping the wait releases its subscription. CALL-26 leaves an
        // admitted event to settle under its original identifier.
        Box::pin(async {})
    }

    fn close(&self) -> BoxFuture<'_, ()> {
        Box::pin(async {
            *self.engine.lock().await = None;
        })
    }
}
