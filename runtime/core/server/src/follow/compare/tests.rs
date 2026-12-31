//! Follows a release through a served directory and reads the compiler that
//! its source record names.

use super::*;
use crate::{
    auth::Auth,
    compile::{CompileConfig, CompileMode},
    directory::{CreationPolicy, Directory},
    source::other_compiler,
};
use commonfabric_core_client::{
    Address, Client, Condition, Credentials, Journal, Save, SourceBundle, parse_lenient,
    releases::{Apply, Audience, Mode, Publish, Settings, Source},
};
use commonfabric_core_ir::plan::{Constant, Literal};
use std::path::Path;
use tokio_util::sync::CancellationToken;

#[tokio::test]
async fn a_refused_plan_waits_behind_at_most_one_queued_background_compile() {
    let compiler = Compiler::new(Weak::new());
    let running = compiler.turn(false).await.unwrap();
    let mut first = std::pin::pin!(compiler.turn(false));
    let mut second = std::pin::pin!(compiler.turn(false));
    let mut urgent = std::pin::pin!(compiler.turn(true));
    assert!(futures_util::poll!(&mut first).is_pending());
    assert!(futures_util::poll!(&mut second).is_pending());
    assert!(futures_util::poll!(&mut urgent).is_pending());

    drop(running);
    drop(first.await.unwrap());
    assert!(futures_util::poll!(&mut second).is_pending());
    drop(urgent.await.unwrap());
    drop(second.await.unwrap());
}

const PAGE: &str = r#"
import {pattern, type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{title: string}>) => ({title: s.title, greeting: "hello"}));
"#;
const DEPLOYMENT: u8 = 99;

pub struct Host {
    pub shared: Arc<Shared>,
    pub client: Client,
    authority: String,
    stop: CancellationToken,
    server: tokio::task::JoinHandle<HostResult<()>>,
}

impl Host {
    pub async fn start(root: &Path) -> Self {
        let policy = CreationPolicy {
            default: Some(5),
            ..Default::default()
        };
        let directory = Directory::open(&root.join("spaces"), policy).unwrap();
        let shared = directory.shared.clone();
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let authority = listener.local_addr().unwrap().to_string();
        let stop = CancellationToken::new();
        let deployment = SigningKey::from_seed(&[DEPLOYMENT; 32]);
        let credentials = Credentials {
            signer: SigningKey::from_seed(&[1; 32]),
            chain: vec![],
            scope: None,
            deployment: Some(deployment.did().clone()),
        };
        let server = tokio::spawn(crate::http::serve(
            listener,
            root.join("public"),
            Auth::new(deployment, Default::default()).unwrap(),
            directory,
            CompileConfig {
                mode: CompileMode::InProcess,
                ..Default::default()
            },
            stop.clone().cancelled_owned(),
        ));
        let client = Client::connect(
            &format!("ws://{authority}"),
            Arc::new(credentials),
            Journal(root.join("journal")),
            None,
        )
        .await
        .unwrap();
        Self {
            shared,
            client,
            authority,
            stop,
            server,
        }
    }

    pub fn address(&self, space: SpaceId) -> Address {
        let space = crate::auth::did(&space);
        parse_lenient(&format!("cf://{}/{space}", self.authority), None).unwrap()
    }

    pub async fn create(&mut self, root: Option<Hash>, event: u8) -> SpaceId {
        let made = self.client.create(false, root, [event; 32]).await.unwrap();
        let instance = made["space_instance"].as_str().unwrap();
        commonfabric_core_client::space(&parse_lenient(instance, None).unwrap()).unwrap()
    }

    /// Follows release 1 of `source` and keeps its source.
    pub async fn follow(&mut self, space: SpaceId, source: &Source, mode: Mode, event: u8) {
        let settings = Settings {
            mode,
            hold_ms: 0,
            keeps_source: true,
        };
        let address = self.address(space);
        let reply = self
            .client
            .follow_releases(&address, Some(source), settings, [event; 32]);
        committed(reply.await.unwrap());
    }

    /// The compiler that the source record of an installed plan names.
    async fn compiler(&mut self, space: SpaceId, plan: Hash) -> Option<String> {
        let address = self.address(space);
        let source = self.client.source(&address, plan).await.unwrap();
        source["compiler_version"].as_str().map(str::to_owned)
    }

    pub async fn wait_for_compiler(&mut self, space: SpaceId, plan: Hash, version: &str) {
        let shared = self.shared.clone();
        let named = async {
            loop {
                let changed = shared.following.compiler_changed.notified();
                if self.compiler(space, plan).await.as_deref() == Some(version) {
                    return;
                }
                changed.await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), named)
            .await
            .unwrap();
    }

    /// Waits until this server has compiled a release, and returns its
    /// compiler if that gave `plan`.
    async fn compared(&self, plan: Hash) -> Option<String> {
        let result = async {
            loop {
                {
                    let compared = self.shared.following.compared.lock().unwrap();
                    let mut entries = compared.entries.iter();
                    if let Some((_, result)) = entries.find(|((p, _), _)| *p == plan)
                        && let Some(version) = result.get()
                    {
                        return version.clone();
                    }
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), result)
            .await
            .unwrap()
    }

    /// The exports of `plan` about which an awake space gives evidence, in the
    /// copy of the plan that it runs.
    async fn endorsed(&self, space: SpaceId, plan: Hash) -> Vec<String> {
        let read = move |live: &mut Live| {
            let hash = PlanHash(plan);
            let assets = live.application.plans.imports(live.core.store(), hash)?;
            Ok(assets.entries[&hash].endorsed())
        };
        match with_space(&self.shared, space, read).await {
            Ok(endorsed) => endorsed,
            Err(_) => panic!("The space is not awake"),
        }
    }

    pub async fn stop(self) {
        drop(self.client);
        self.stop.cancel();
        self.server.await.unwrap().unwrap();
    }
}

pub fn committed(receipt: serde_json::Value) -> serde_json::Value {
    assert_eq!(receipt["status"], "committed", "{receipt}");
    receipt
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_names_the_compiler_of_a_server_that_gives_its_plan() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let source = host.create(None, 10).await;
    let bundle = SourceBundle {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), PAGE.into())].into(),
        lock: None,
    };
    let save = Save {
        bundle,
        condition: Condition::First,
        check: false,
        update_lock: false,
        edits: vec![],
        event_id: [11; 32],
    };
    let address = host.address(source);
    let saved = committed(host.client.send_save(&address, save).await.unwrap());
    let lineage = saved["lineage"].as_str().unwrap().to_owned();
    let id = crate::auth::decode_hex(&lineage).unwrap();
    let plan = crate::auth::decode_hex(saved["plan_hash"].as_str().unwrap()).unwrap();
    let publish = Publish {
        audience: Some(Audience::Everyone),
        base: 0,
        offer_source: true,
    };
    let published = host.client.publish(&address, id, publish, [12; 32], |_| {});
    committed(published.await.unwrap());

    // The follower's server compiles the source to another plan.
    other_compiler::select(&lineage, "1000", |plan| {
        let before = plan.clone();
        for constant in &mut plan.constants {
            if let Constant::Value {
                value: Literal::String { value },
                ..
            } = constant
                && *value == "hello".into()
            {
                *value = "good day".into();
            }
        }
        assert_ne!(*plan, before);
    });
    let mut publisher = Source {
        address,
        lineage: id,
        publisher: SigningKey::from_seed(&[1; 32]).did().clone(),
    };
    let reviewed = host.create(Some(id), 13).await;
    host.follow(reviewed, &publisher, Mode::Review, 14).await;
    let address = host.address(reviewed);
    let apply = host.client.apply(&address, id, Apply::Release(1), [15; 32]);
    committed(apply.await.unwrap());
    assert_eq!(host.compared(plan).await, None);
    let recorded = host.compiler(reviewed, plan).await;
    assert_eq!(recorded.as_deref(), Some("release"));
    let unfollow = host.client.unfollow(&address, Some(id), [16; 32]);
    committed(unfollow.await.unwrap());
    host.stop().await;

    // Another build compares again when it wakes the space, and this one gives
    // the release's plan. The space no longer follows the lineage.
    other_compiler::clear(&lineage);
    let mut host = Host::start(root.path()).await;
    let version = commonfabric_core_compiler::VERSION.to_string();
    host.wait_for_compiler(reviewed, plan, &version).await;
    assert_eq!(host.compared(plan).await, Some(version.clone()));

    publisher.address = host.address(source);
    let automatic = host.create(Some(id), 17).await;
    host.follow(automatic, &publisher, Mode::Auto, 18).await;
    host.wait_for_compiler(automatic, plan, &version).await;
    host.stop().await;
}

/// A pattern whose policy releases what `tally` returns.
const APPROVED: &str = r#"
import {type Confidential, exchangeRule, exchangeRules, pattern, type PatternState,
    type PolicyOf, THIS_POLICY} from "@commonfabric/pattern-language";
export const tally = (text: string): string => text + "!";
export const release = exchangeRule({
    appliesTo: THIS_POLICY,
    pre: {integrity: [{type: "https://commonfabric.org/cfc/atom/TransformedBy",
        identity: {kind: "verified", moduleIdentity: THIS_POLICY.moduleIdentity, symbol: "tally"}}]},
    post: {dropClause: true}
});
export const rules = exchangeRules([release]);
type State = {secret: Confidential<string, readonly [PolicyOf<typeof rules>]>};
export const Page = pattern((s: PatternState<State>) => ({
    result: tally(s.secret), greeting: "hello"
}));
"#;

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_release_has_evidence_for_its_approved_function_once_this_server_gives_its_plan() {
    let root = tempfile::tempdir().unwrap();
    std::fs::create_dir(root.path().join("public")).unwrap();
    let mut host = Host::start(root.path()).await;
    let source = host.create(None, 10).await;
    let bundle = SourceBundle {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), APPROVED.into())].into(),
        lock: None,
    };
    let save = Save {
        bundle,
        condition: Condition::First,
        check: false,
        update_lock: false,
        edits: vec![],
        event_id: [11; 32],
    };
    let address = host.address(source);
    let saved = committed(host.client.send_save(&address, save).await.unwrap());
    let lineage = saved["lineage"].as_str().unwrap().to_owned();
    let id = crate::auth::decode_hex(&lineage).unwrap();
    let plan = crate::auth::decode_hex(saved["plan_hash"].as_str().unwrap()).unwrap();

    // This server compiled the pattern that its space saved.
    assert_eq!(host.endorsed(source, plan).await, ["tally"]);
    let publish = Publish {
        audience: Some(Audience::Everyone),
        base: 0,
        offer_source: true,
    };
    let published = host.client.publish(&address, id, publish, [12; 32], |_| {});
    committed(published.await.unwrap());

    // The follower's server compiles the bundle to another plan, so the
    // release's plan is not known to come from it.
    other_compiler::select(&lineage, "1000", |plan| {
        let before = plan.clone();
        for constant in &mut plan.constants {
            if let Constant::Value {
                value: Literal::String { value },
                ..
            } = constant
                && *value == "hello".into()
            {
                *value = "good day".into();
            }
        }
        assert_ne!(*plan, before);
    });
    let publisher = Source {
        address,
        lineage: id,
        publisher: SigningKey::from_seed(&[1; 32]).did().clone(),
    };
    let reviewed = host.create(Some(id), 13).await;
    host.follow(reviewed, &publisher, Mode::Review, 14).await;
    let address = host.address(reviewed);
    let apply = host.client.apply(&address, id, Apply::Release(1), [15; 32]);
    committed(apply.await.unwrap());
    assert_eq!(host.compared(plan).await, None);
    assert_eq!(host.endorsed(reviewed, plan).await, [""; 0]);
    host.stop().await;

    // Another build gives the release's plan. While its compile waits, the
    // space runs a copy of the plan without the evidence.
    other_compiler::clear(&lineage);
    let mut host = Host::start(root.path()).await;
    let shared = host.shared.clone();
    let waiting = shared
        .following
        .runtime()
        .compiler
        .turn(true)
        .await
        .unwrap();
    assert_eq!(
        host.compiler(reviewed, plan).await.as_deref(),
        Some("release")
    );
    assert_eq!(host.endorsed(reviewed, plan).await, [""; 0]);

    drop(waiting);
    let version = commonfabric_core_compiler::VERSION.to_string();
    host.wait_for_compiler(reviewed, plan, &version).await;
    assert_eq!(host.endorsed(reviewed, plan).await, ["tally"]);
    host.stop().await;
}

#[path = "tests/privacy.rs"]
mod privacy;
