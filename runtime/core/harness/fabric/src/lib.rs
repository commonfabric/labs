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
    sync::{Arc, OnceLock},
};

use commonfabric_core_address::{Address, Entity, parse_lenient};
use commonfabric_core_client::{
    self as client, Client, ClientConfig, ClientError, Credentials, Id, Journal,
};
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
use readers::reads;
pub use readers::{floor, stated};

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
    // A message can arrive while a call holds the engine. The identity
    // authenticated for this provider stays fixed for its session.
    issuer: OnceLock<String>,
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
    the person in the profile's `ceiling`, which \
    `cf-harness config person` does.";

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
            issuer: OnceLock::new(),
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
    /// The person the agent acts for: the issuer of the first link.
    pub fn person(&self) -> Result<MlDsa65Did> {
        let path = self.delegation.first().ok_or("Missing delegation")?;
        let read = || Result::Ok(Delegation::decode(&fs::read(path)?)?.issuer);
        read().map_err(|error| {
            let path = path.display();
            format!("The delegation {path} cannot be used: {error}.").into()
        })
    }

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
        self.open(reads(ceiling)?, journal_name, 0).await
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

    /// `hops` is the count of the request that the connection works on
    /// (VIEW-70), or zero.
    async fn open(
        &self,
        bound: Vec<MlDsa65Did>,
        journal_name: &str,
        hops: u32,
    ) -> Result<Delegated> {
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
        let mut client = Client::connect_with_config(
            &format!("{scheme}://{}", target.authority()),
            Arc::new(credentials),
            journal,
            None,
            ClientConfig {
                hops,
                ..ClientConfig::default()
            },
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
            .open(bound.clone(), opening.session.as_str(), opening.hops)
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
            self.issuer.get_or_init(|| engine.issuer.to_string());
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

    fn delegation_issuer(&self) -> Option<&str> {
        self.issuer.get().map(String::as_str)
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

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_identity::Kind;
    use commonfabric_core_ir::plan::{LineageId, PlanHash, WorkCounts};
    use commonfabric_core_protocol::describe::{Field, Type};
    use harness_loop::{Canceled, Files, Progress};

    pub(super) fn key(n: u8) -> SigningKey {
        SigningKey::from_seed(&[n; 32])
    }

    /// The instance `row` in the space of `key(space)`.
    pub(super) fn row(space: u8, row: u8) -> Address {
        let space = format!("cf://127.0.0.1:1/{}", key(space).did());
        let space = parse_lenient(&space, None).unwrap();
        client::at(&space, Entity::Row([row; 32]), vec![]).unwrap()
    }

    /// A label with one clause that names `people` as alternatives.
    pub(super) fn people(people: &[&str]) -> Label {
        let mut label = Label::default();
        let clause = people.iter().map(|p| Atom::User((*p).into())).collect();
        label.0.confidentiality.push(clause);
        label
    }

    pub(super) fn field(id: u32, name: &str, ty: Type) -> Field {
        Field {
            id,
            name: name.into(),
            optional: false,
            label: String::new(),
            ty,
        }
    }

    pub(super) fn text(id: u32, name: &str) -> Field {
        field(id, name, Type::Scalar("text".into()))
    }

    /// An export with no parameters, rows, event or result.
    pub(super) fn sample(name: &str, kind: ExportKind) -> Export {
        Export {
            id: 1,
            name: name.into(),
            kind,
            description: None,
            parameters: vec![],
            rows: None,
            event: None,
            result: None,
            effects: vec![],
            requirements: vec![],
            work: WorkCounts {
                rows_returned: true,
                changes_since_read: false,
                relations_scanned: Default::default(),
                reference_hops: 0,
                other_spaces: 0,
                first_result_round_trips: 1,
            },
            needs_person: false,
            callable: None,
        }
    }

    pub(super) fn described(exports: Vec<Export>) -> Described {
        Described {
            origins: None,
            existence: None,
            seq: 1,
            request_id: 1,
            lineage: LineageId([4; 32]),
            plan_hash: PlanHash([5; 32]),
            system: false,
            exports,
            indexes: vec![],
        }
    }

    struct Unused;

    impl Files for Unused {
        fn put(
            &self,
            _: Vec<u8>,
            _: Option<String>,
        ) -> BoxFuture<'_, std::result::Result<FileRef, Fault>> {
            unreachable!()
        }

        fn read(&self, _: &Digest) -> std::result::Result<Vec<u8>, Fault> {
            unreachable!()
        }
    }

    impl Progress for Unused {
        fn report(&self, _: &str) {}
    }

    /// The files of a provider that acts as key 2 for the person with key 1.
    /// No server listens at the address of its target.
    struct Configured {
        dir: tempfile::TempDir,
        settings: Map<String, Value>,
    }

    impl Configured {
        fn new(expires: u64) -> Self {
            let dir = tempfile::tempdir().unwrap();
            let link = Delegation::issue(
                &key(1),
                key(2).did().clone(),
                Some(key(99).did().clone()),
                Kind::ActsFor,
                Scope::ALL,
                0,
                Some(expires),
            )
            .unwrap();
            let path = dir.path();
            fs::write(path.join("agent"), [2; 32]).unwrap();
            fs::write(path.join("link"), link.encode().unwrap()).unwrap();
            let settings = json!({
                "target":row(10, 3).to_string(),"identity":path.join("agent"),
                "delegation":[path.join("link")],"deployment":key(99).did().as_str(),
                "journal":path.join("journal"),
            });
            let settings = settings.as_object().unwrap().clone();
            Self { dir, settings }
        }

        fn valid() -> Self {
            Self::new(client::now() + 600_000)
        }

        fn with(&self, name: &str, value: Value) -> Map<String, Value> {
            let mut settings = self.settings.clone();
            settings.insert(name.into(), value);
            settings
        }

        fn profile(&self, ceiling: Label) -> SnapshotProfile {
            let mut snapshot: Value =
                serde_json::from_str(include_str!("../../records/examples/Snapshot.session.json"))
                    .unwrap();
            let mut profile = snapshot["profile"].take();
            profile["providers"] = json!([{
                "name":"work","trust":"mediator","mediator":"server","required":true,
                "tools":["note"],
                "source":{"built_in":{"provider":"fabric","settings":self.settings}},
            }]);
            let mut profile: SnapshotProfile = serde_json::from_value(profile).unwrap();
            profile.ceiling = ceiling;
            profile
        }

        /// The fault that keeps a provider with `profile` closed.
        async fn refused(&self, profile: &SnapshotProfile) -> Fault {
            let provider = Fabric::new(&self.settings).unwrap();
            let opened = provider
                .open(Opening {
                    entry: &profile.providers[0],
                    profile,
                    session: &"session_1".into(),
                    workspace: "/workspace",
                    parent: None,
                    hops: 0,
                })
                .await;
            assert!(!provider.health().await.reachable);
            assert_eq!(provider.delegation_issuer(), None);
            opened.unwrap_err()
        }
    }

    fn settings(settings: Map<String, Value>) -> Settings {
        serde_json::from_value(Value::Object(settings)).unwrap()
    }

    #[test]
    fn t_tool_13_settings_name_every_file_and_nothing_else() {
        let configured = Configured::valid();
        assert!(Fabric::new(&configured.settings).is_ok());
        let mut missing = configured.settings.clone();
        missing.remove("journal");
        for wrong in [missing, configured.with("secret", json!("seed"))] {
            let Err(fault) = Fabric::new(&wrong) else {
                panic!("accepted {wrong:?}")
            };
            assert_eq!(fault.boundary, Boundary::Configuration);
            assert_eq!(fault.class, Class::configuration());
        }
    }

    #[test]
    fn the_same_key_and_chain_on_one_deployment_are_the_same_authority() {
        let configured = Configured::valid();
        let own = settings(configured.settings.clone());
        for name in ["target", "journal"] {
            assert!(own.same_authority(&configured.with(name, json!("other"))));
        }
        for name in ["deployment", "identity"] {
            assert!(!own.same_authority(&configured.with(name, json!("other"))));
        }
        assert!(!own.same_authority(&configured.with("delegation", json!([]))));
        assert!(!own.same_authority(&Map::new()));
    }

    #[test]
    fn credentials_bound_the_scope_that_the_last_link_grants() {
        let configured = Configured::valid();
        let person = key(1).did().clone();
        let own = settings(configured.settings.clone());
        let (target, credentials, scope) = own.credentials(vec![person.clone()]).unwrap();
        assert_eq!(target, row(10, 3));
        assert_eq!(credentials.signer.did(), key(2).did());
        assert_eq!(credentials.deployment.as_ref(), Some(key(99).did()));
        assert_eq!(scope.reads, Some(vec![person.clone()]));
        assert!(!scope.further);

        // A seed may be stored as text.
        let hex = configured.dir.path().join("hex");
        fs::write(&hex, format!("{}\n", hex::encode([2; 32]))).unwrap();
        let (_, credentials, _) = settings(configured.with("identity", json!(hex)))
            .credentials(vec![])
            .unwrap();
        assert_eq!(credentials.signer.did(), key(2).did());

        let (address, issuer) = own.request_queue(&people(&[person.as_str()])).unwrap();
        assert_eq!(address, target.to_string());
        assert_eq!(issuer, person.to_string());
        assert!(configured.dir.path().join("journal").is_dir());

        let verb = export(&target, "save").unwrap().to_string();
        for wrong in [
            configured.with("target", json!(verb)),
            configured.with("delegation", json!([])),
            configured.with("identity", json!("/missing/seed")),
        ] {
            assert!(settings(wrong).request_queue(&Label::default()).is_err());
        }
    }

    #[test]
    fn exports_and_the_space_are_addressed_from_an_instance() {
        let instance = row(10, 3);
        let verb = export(&instance, "save").unwrap();
        assert_eq!(verb.entity(), instance.entity());
        assert_eq!(verb.tokens().len(), 1);
        let space = space(&instance).unwrap();
        assert!(matches!(space.entity(), Some(Entity::SpaceInstance)));
        assert_eq!(space.space(), instance.space());
    }

    #[test]
    fn t_tool_18_only_refused_credentials_are_an_authority_fault() {
        use commonfabric_core_identity::IdentityError;

        let refused = |class: Option<&str>| ClientError::Refused {
            class: class.map(Into::into),
            message: "Refused".into(),
        };
        for error in [
            ClientError::Unreachable("expired".into()).into(),
            refused(Some("authority")).into(),
            client::Failure(json!({"status":"refused","reason":"authentication"})).into(),
            IdentityError::InvalidDelegation.into(),
        ] {
            let fault = failure(error);
            assert_eq!(fault.class, Class::authority(), "{fault:?}");
            assert_eq!(fault.boundary, Boundary::Mediator);
        }
        for error in [
            ClientError::Unreachable("restart".into()).into(),
            ClientError::Timeout.into(),
            refused(None).into(),
            client::Failure(json!({"status":"refused"})).into(),
            "Missing outcome".into(),
        ] {
            let fault = failure(error);
            assert_eq!(fault.class, Class::fault(), "{fault:?}");
        }
    }

    #[tokio::test]
    async fn a_provider_needs_the_server_as_its_mediator() {
        let configured = Configured::valid();
        let mut profile = configured.profile(Label::default());
        profile.providers[0].mediator = Some("bakery-server".into());
        let fault = configured.refused(&profile).await;
        assert_eq!(fault.class, Class::configuration());
        assert_eq!(fault.boundary, Boundary::Mediator);
    }

    #[tokio::test]
    async fn t_ident_17_a_ceiling_that_is_no_read_bound_opens_nothing() {
        let configured = Configured::valid();
        let ceiling = people(&["did:ada", "did:ben"]);
        let fault = configured.refused(&configured.profile(ceiling)).await;
        assert_eq!(fault.class, Class::configuration());
        assert_eq!(fault.boundary, Boundary::Configuration);
    }

    #[tokio::test]
    async fn an_ended_delegation_and_an_unreachable_server_are_different_faults() {
        let ceiling = || people(&[key(1).did().as_str()]);
        let ended = Configured::new(1000);
        // The file still names the person even when opening the session fails.
        let person = settings(ended.settings.clone()).person().unwrap();
        assert_eq!(&person, key(1).did());
        let fault = ended.refused(&ended.profile(ceiling())).await;
        assert_eq!(fault.class, Class::authority(), "{fault:?}");
        let away = Configured::valid();
        for ceiling in [ceiling(), Label::default()] {
            let fault = away.refused(&away.profile(ceiling)).await;
            assert_eq!(fault.class, Class::fault(), "{fault:?}");
        }
    }

    #[tokio::test]
    async fn every_kind_of_session_reports_an_unreachable_server() {
        let own = settings(Configured::valid().settings);
        // The files are gone, so no session reaches the connection.
        assert!(own.connect(&Label::default(), "queue").await.is_err());
        let configured = Configured::valid();
        let own = settings(configured.settings.clone());
        let ceiling = people(&[key(1).did().as_str()]);
        let target = row(10, 3);
        let opened = [
            own.connect(&ceiling, "queue").await.err(),
            own.connect_queue(&ceiling, "queue", &target).await.err(),
            own.connect_private(&ceiling, "queue", &target).await.err(),
        ];
        for error in opened {
            let error = error.expect("no server listens");
            assert!(!readers::not_found(&*error), "{error}");
            assert!(!authority_error(&*error), "{error}");
        }
    }

    #[test]
    fn a_binding_uses_a_released_reference_at_its_declared_position() {
        let context = CallContext {
            call: "call_1".into(),
            session: "session_1".into(),
            run: "run_1".into(),
            ceiling: Label::default(),
            conversation: Label::default(),
            evidence: vec![],
            delegate: None,
            deadline: Timestamp(client::now() + 60_000),
        };
        let address = row(10, 3).to_string();
        let order = row(10, 4).to_string();
        let reference = |pointer: &str, identity: &str| Reference {
            pointer: pointer.into(),
            referent: Referent {
                identity: identity.into(),
                kind: "instance".into(),
                space: None,
                label: Some(people(&["ada"])),
                shape: "an order".into(),
            },
            held: None,
        };
        let references = [
            reference("/reference", &address),
            reference("/handles/0", &order),
        ];
        let canceled = Canceled::new();
        let tool = ToolName::new("fabric_call").unwrap();
        let input = json!({});
        let call = Call {
            observations: None,
            ifc: None,
            context: &context,
            tool: &tool,
            input: &input,
            references: &references,
            canceled: &canceled,
            files: &Unused,
            progress: &Unused,
        };
        let mut args = json!({"reference":"h_instance"});
        views::bindings(call, "bind", &mut args).unwrap();
        assert_eq!(args, json!({"binding":address}));
        assert!(views::bindings(call, "bind", &mut json!({"binding":address})).is_err());
        assert!(
            views::bindings(
                call,
                "bind",
                &mut json!({"reference":"h_instance","binding":"another"})
            )
            .is_err()
        );
        let mut args =
            json!({"bindings":{"count":3},"handles":["h_order"],"references":{"order":0}});
        views::bindings(call, "create", &mut args).unwrap();
        assert_eq!(args, json!({"bindings":{"count":3,"order":order}}));
        for mut args in [
            json!({"references":{"order":1}}),
            json!({"references":{"order":0},"bindings":{"order":3}}),
            json!({"bindings":{"order":address}}),
        ] {
            assert!(views::bindings(call, "create", &mut args).is_err());
        }
    }

    #[tokio::test]
    async fn a_closed_provider_answers_no_call() {
        let configured = Configured::valid();
        let provider = Fabric::new(&configured.settings).unwrap();
        let authority = provider.authority().unwrap();
        assert!(authority.contains(key(99).did().as_str()));
        let tool = ToolName::new("fabric_call").unwrap();
        let input = json!({"instance":row(10, 3).to_string(),"verb":"save","args":{}});
        // An unknown verb may reach outside the deployment.
        assert_eq!(provider.effect_of(&tool, &input), EffectClass::External);
        let context = CallContext {
            call: "call_1".into(),
            session: "session_1".into(),
            run: "run_1".into(),
            ceiling: Label::default(),
            conversation: Label::default(),
            evidence: vec![],
            delegate: None,
            deadline: Timestamp(client::now() + 60_000),
        };
        let canceled = Canceled::new();
        let call = Call {
            observations: None,
            ifc: None,
            context: &context,
            tool: &tool,
            input: &input,
            references: &[],
            canceled: &canceled,
            files: &Unused,
            progress: &Unused,
        };
        provider.cancel(&context.call).await;
        provider.close().await;
        for fault in [
            provider.invoke(call).await.unwrap_err(),
            provider.outcome(call).await.unwrap_err(),
            provider.settled(call).await.unwrap_err(),
        ] {
            assert_eq!(fault.class, Class::fault());
            assert_eq!(fault.detail.as_deref(), Some("Closed session"));
        }
    }

    mod request_settings {
        use super::*;
        use commonfabric_core_identity::{Covered, IdentityError, Kind};
        use tempfile::TempDir;

        /// The settings of an agent that acts for a person in the spaces of
        /// `spaces`. Their target is an instance in the person's own space.
        fn settings(files: &TempDir, spaces: Covered<MlDsa65Did>) -> (Settings, String, String) {
            let person = SigningKey::from_seed(&[1; 32]);
            let agent = SigningKey::from_seed(&[2; 32]);
            let deployment = SigningKey::from_seed(&[3; 32]);
            let link = Delegation::issue(
                &person,
                agent.did().clone(),
                Some(deployment.did().clone()),
                Kind::ActsFor,
                Scope {
                    spaces,
                    ..Scope::ALL
                },
                client::now() - 1000,
                Some(client::now() + 600_000),
            )
            .unwrap();
            let path = files.path();
            fs::write(path.join("agent"), hex::encode([2; 32])).unwrap();
            fs::write(path.join("link"), link.encode().unwrap()).unwrap();
            let person = person.did().to_string();
            let target = format!("cf://127.0.0.1:1/{person}/{}", Entity::Row([7; 32]));
            let settings = Settings {
                target: target.clone(),
                deployment: deployment.did().to_string(),
                identity: path.join("agent"),
                delegation: vec![path.join("link")],
                journal: path.join("journal"),
            };
            (settings, target, person)
        }

        #[test]
        fn a_request_queue_has_the_target_and_the_person_of_its_settings() {
            let files = TempDir::new().unwrap();
            let (mut settings, target, person) = settings(&files, Covered::All);
            let queue = settings.request_queue(&Label::default()).unwrap();
            assert_eq!(queue, (target, person.clone()));
            assert!(settings.journal.is_dir());

            settings.target = format!("cf://127.0.0.1:1/{person}");
            let refused = settings.request_queue(&Label::default()).unwrap_err();
            assert_eq!(refused.to_string(), "Expected a Fabric instance address");
        }

        #[tokio::test]
        async fn a_delegation_for_another_space_opens_no_connection() {
            let files = TempDir::new().unwrap();
            let other = SigningKey::from_seed(&[4; 32]).did().clone();
            let (settings, ..) = settings(&files, Covered::Only(vec![other]));
            let refused = settings.connect(&Label::default(), "worker").await;
            let refused = refused.err().unwrap();
            assert!(matches!(
                refused.downcast_ref(),
                Some(IdentityError::InvalidDelegation)
            ));
        }
    }
}
