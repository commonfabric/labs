//! Runs workload clients against a signed loopback directory.

use std::{fs, net::SocketAddr, path::Path, time::Duration};

use commonfabric_core_abi::session::{ClientKind, Control, CoreSupport, Open};
use commonfabric_core_identity::{SigningKey, verify_principal_signature};
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, random_key},
    compile::{CompileConfig, CompileMode},
    directory::Directory,
    http::serve,
    lifecycle::{SessionConfig, open_bytes, welcome_bytes},
    queue::Limits,
};
use futures_util::{SinkExt, StreamExt};
use tokio::{
    net::{TcpListener, TcpStream},
    sync::oneshot,
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

#[allow(dead_code)]
#[path = "../../../server/tests/support/installed.rs"]
pub mod installed;

pub const SPACE: u8 = 254;
pub const LIMIT: Duration = Duration::from_secs(30);
pub type Wire = WebSocketStream<MaybeTlsStream<TcpStream>>;

pub struct Server {
    address: SocketAddr,
    stop: oneshot::Sender<()>,
    task: tokio::task::JoinHandle<HostResult<()>>,
}

impl Server {
    pub async fn start(root: &Path) -> Self {
        let public = root.join("public");
        fs::create_dir_all(&public).unwrap();
        let directory = Directory::open(&root.join("spaces"), Default::default()).unwrap();
        let auth = Auth::new(
            SigningKey::from_seed(&[255; 32]),
            SessionConfig {
                limits: Limits {
                    max_sessions: 160,
                    events_per_principal_instance_per_second: 1000,
                    ..Default::default()
                },
                events_per_second: 1000,
                ..Default::default()
            },
        )
        .unwrap();
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (stop, done) = oneshot::channel();
        let task = tokio::spawn(serve(
            listener,
            public,
            auth,
            directory,
            CompileConfig {
                mode: CompileMode::InProcess,
                ..Default::default()
            },
            async {
                let _ = done.await;
            },
        ));
        Self {
            address,
            stop,
            task,
        }
    }

    /// Checks both signatures and binds the open to this listener's authority.
    pub async fn connect(&self, key: &SigningKey) -> Wire {
        let mut request = format!("ws://{}/ws", self.address)
            .into_client_request()
            .unwrap();
        request
            .headers_mut()
            .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        let (mut socket, _) = connect_async(request).await.unwrap();
        let Control::Challenge {
            nonce, identity, ..
        } = control(&mut socket).await
        else {
            panic!("Expected challenge")
        };
        assert_eq!(identity, SigningKey::from_seed(&[255; 32]).did().as_str());
        let client_nonce = random_key().unwrap().to_bytes()[..16].try_into().unwrap();
        let open = Control::Open(Open {
            kind: ClientKind::Engine(CoreSupport {
                formats: vec![1],
                profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
            }),
            understands: vec!["base".into()],
            requires: vec!["base".into()],
            client_nonce,
            keys: vec![],
            signing_key: key.public_key().to_vec(),
            signature: key
                .try_sign(&open_bytes(&nonce, &identity, &self.address.to_string()))
                .unwrap()[1952..]
                .to_vec(),
            chain: vec![],
            scope: None,
            client: None,
        });
        socket
            .send(Message::Binary(open.encode().unwrap().into()))
            .await
            .unwrap();
        let Control::Welcome {
            principal,
            server_signature,
            ..
        } = control(&mut socket).await
        else {
            panic!("Expected welcome")
        };
        assert_eq!(principal, key.did().as_str());
        verify_principal_signature(
            &identity,
            &welcome_bytes(&client_nonce, &principal),
            &server_signature,
        )
        .unwrap();
        socket
    }

    pub async fn stop(self) {
        self.stop.send(()).unwrap();
        self.task.await.unwrap().unwrap();
    }
}

async fn control(socket: &mut Wire) -> Control {
    let Some(Ok(Message::Binary(data))) = timeout(LIMIT, socket.next()).await.unwrap() else {
        panic!("Expected binary session control")
    };
    Control::decode(&data).unwrap()
}
