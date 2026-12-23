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

const PAGE: &str = r#"
import {pattern} from "@commonfabric/pattern-language";
export const Page = pattern(() => ({greeting: "hello"}));
"#;
const DEPLOYMENT: u8 = 99;

struct Host {
    shared: Arc<Shared>,
    client: Client,
    authority: String,
    stop: CancellationToken,
    server: tokio::task::JoinHandle<HostResult<()>>,
}

impl Host {
    async fn start(root: &Path) -> Self {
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

    fn address(&self, space: SpaceId) -> Address {
        let space = crate::auth::did(&space);
        parse_lenient(&format!("cf://{}/{space}", self.authority), None).unwrap()
    }

    async fn create(&mut self, root: Option<Hash>, event: u8) -> SpaceId {
        let made = self.client.create(false, root, [event; 32]).await.unwrap();
        let instance = made["space_instance"].as_str().unwrap();
        commonfabric_core_client::space(&parse_lenient(instance, None).unwrap()).unwrap()
    }

    async fn compiler(&mut self, space: SpaceId, plan: Hash) -> String {
        let address = self.address(space);
        let source = self.client.source(&address, plan).await.unwrap();
        source["compiler_version"].as_str().unwrap().to_owned()
    }

    /// Waits until the server has compiled a release's source.
    async fn compared(&self, plan: Hash) -> Option<String> {
        let result = async {
            loop {
                let compared = self.shared.following.compared.lock().await;
                let mut entries = compared.entries.iter();
                if let Some((_, version)) = entries.find(|((p, _), _)| *p == plan) {
                    return version.clone();
                }
                drop(compared);
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        tokio::time::timeout(Duration::from_secs(60), result)
            .await
            .unwrap()
    }

    async fn stop(self) {
        drop(self.client);
        self.stop.cancel();
        self.server.await.unwrap().unwrap();
    }
}

fn committed(receipt: serde_json::Value) -> serde_json::Value {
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
    });
    let follower = host.create(Some(id), 13).await;
    let publisher = Source {
        address,
        lineage: id,
        publisher: SigningKey::from_seed(&[1; 32]).did().clone(),
    };
    let settings = Settings {
        mode: Mode::Review,
        hold_ms: 0,
        keeps_source: true,
    };
    let address = host.address(follower);
    let follow = host
        .client
        .follow_releases(&address, Some(&publisher), settings, [14; 32]);
    committed(follow.await.unwrap());
    let apply = host
        .client
        .apply(&address, id, Apply::Release(1), [15; 32]);
    committed(apply.await.unwrap());
    assert_eq!(host.compared(plan).await, None);
    assert_eq!(host.compiler(follower, plan).await, "release");
    host.stop().await;

    // Another build compares again, and this one gives the release's plan.
    other_compiler::clear(&lineage);
    let mut host = Host::start(root.path()).await;
    host.compiler(follower, plan).await;
    let version = commonfabric_core_compiler::VERSION.to_string();
    assert_eq!(host.compared(plan).await.as_ref(), Some(&version));
    let recorded = async {
        while host.compiler(follower, plan).await != version {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(60), recorded)
        .await
        .unwrap();
    host.stop().await;
}
