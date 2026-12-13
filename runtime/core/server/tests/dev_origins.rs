//! Exercises development origins against the row-server binary over loopback TCP.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::{
    fs,
    io::{BufRead, BufReader},
    net::{SocketAddr, TcpStream},
    process::{Child, Command, Stdio},
};

use commonfabric_core_abi::session::{ClientKind, Control, Open};
use commonfabric_core_identity::SigningKey;
use commonfabric_core_server::auth::PROTOCOL;
use serde_json::json;
use tokio_tungstenite::tungstenite::{
    Error, HandshakeError, WebSocket, client, client::IntoClientRequest,
};

const SERVER: &str = env!("CARGO_BIN_EXE_commonfabric-row-server");
const ORIGIN: &str = "https://example.ts.net:8090";
const AUTHORITY: &str = "example.ts.net:8090";

struct Server {
    child: Child,
    _dir: tempfile::TempDir,
    address: SocketAddr,
    ws: String,
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

impl Server {
    fn start() -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("seed"), [99; 32]).unwrap();
        fs::create_dir_all(dir.path().join("public")).unwrap();

        fs::write(dir.path().join("seed"), [99; 32]).unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"creators":{}}"#).unwrap();
        let mut config = json!({"data_dir":"."});
        config["listen"] = json!("127.0.0.1:0");
        config["static_dir"] = json!("public");
        config["dev_origins"] = json!([ORIGIN, "http://[::1]:9000"]);
        fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
        let child = Command::new(SERVER)
            .current_dir(dir.path())
            .env("CF_ROW_SIGNING_SEED_FILE", "seed")
            .args([
                "--dev-origin",
                "https://other.example",
                "--dev-origin",
                "http://localhost:3000",
                "server.json",
            ])
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut server = Self {
            child,
            _dir: dir,
            address: ([127, 0, 0, 1], 0).into(),
            ws: "/ws".into(),
        };
        let mut line = String::new();
        BufReader::new(server.child.stderr.as_mut().unwrap())
            .read_line(&mut line)
            .unwrap();
        server.address = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
            .unwrap_or_else(|| panic!("Server failed to start: {line}"))
            .parse()
            .unwrap();
        server
    }

    fn upgrade(&self, host: &str, origin: Option<&str>) -> Result<WebSocket<TcpStream>, u16> {
        let mut request = format!("ws://{}{}", self.address, self.ws)
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        headers.insert("host", host.parse().unwrap());
        headers.insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        if let Some(origin) = origin {
            headers.insert("origin", origin.parse().unwrap());
        }
        match client(request, TcpStream::connect(self.address).unwrap()) {
            Ok((socket, _)) => Ok(socket),
            Err(HandshakeError::Failure(Error::Http(response))) => Err(response.status().as_u16()),
            Err(error) => panic!("WebSocket handshake failed: {error}"),
        }
    }
}
#[test]
fn opens_binary_sessions_with_preserved_and_rewritten_hosts() {
    let server = Server::start();
    let address = server.address.to_string();
    let localhost = format!("localhost:{}", server.address.port());
    for (host, origin) in [
        (AUTHORITY, ORIGIN),
        (&address, ORIGIN),
        (&localhost, ORIGIN),
        (&address, &format!("http://{address}")),
        (&localhost, &format!("http://{localhost}")),
        ("other.example", "https://other.example"),
        ("localhost:3000", "http://localhost:3000"),
        ("[::1]:9000", "http://[::1]:9000"),
    ] {
        let mut socket = server.upgrade(host, Some(origin)).unwrap();
        let message = socket.read().unwrap();
        let Control::Challenge {
            nonce, identity, ..
        } = Control::decode(&message.into_data()).unwrap()
        else {
            panic!()
        };
        let key = SigningKey::from_seed(&[1; 32]);
        let authority = origin.split_once("://").unwrap().1;
        let bytes = commonfabric_core_server::lifecycle::open_bytes(&nonce, &identity, authority);
        let open = Control::Open(Open {
            kind: ClientKind::Row,
            signing_key: key.did().to_string(),
            signature: key.try_sign(&bytes).unwrap().to_vec(),
            understands: vec!["base".into()],
            requires: vec![],
            chain: vec![],
            scope: None,
            client: None,
            client_nonce: [1; 16],
        });
        socket
            .send(tokio_tungstenite::tungstenite::Message::Binary(
                open.encode().unwrap().into(),
            ))
            .unwrap();
        assert!(matches!(
            Control::decode(&socket.read().unwrap().into_data()),
            Some(Control::Welcome { .. })
        ));
    }
}
#[test]
fn rejects_unlisted_origins_and_hosts_unrelated_to_the_matching_origin() {
    let server = Server::start();
    let address = server.address.to_string();
    for (host, origin) in [
        (address.as_str(), Some("https://evil.example")),
        (&address, Some("http://example.ts.net:8090")),
        (&address, Some("https://example.ts.net:8090.evil.com")),
        (&address, Some("https://example.ts.net:8091")),
        (&address, Some("https://EXAMPLE.ts.net:8090")),
        (&address, Some("https://example.ts.net:8090/")),
        ("other.example", Some(ORIGIN)),
        ("example.ts.net", Some(ORIGIN)),
        ("evil.example", Some(ORIGIN)),
        ("EXAMPLE.ts.net:8090", Some(ORIGIN)),
        (AUTHORITY, Some(format!("http://{address}").as_str())),
    ] {
        assert_eq!(
            server.upgrade(host, origin).unwrap_err(),
            403,
            "{host} {origin:?}"
        );
    }
}

#[test]
fn rejects_invalid_cli_and_file_origins_before_opening_the_server() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("seed"), [99; 32]).unwrap();
    fs::create_dir_all(dir.path().join("public")).unwrap();
    for (index, invalid) in [
        "*",
        "https://*.example",
        "https://host/path",
        "javascript:alert(1)",
        "https://host/",
        "https://host?query",
        "https://host#fragment",
        "https://user:password@host",
        "http://",
        "http://:8090",
        "http://host:",
        "http://host:65536",
        "http://host:bad",
        "http://host:+1",
        "https://host name",
        "https://[invalid]",
        "https://127.0.0.999",
        "https://bad..host",
        "",
    ]
    .iter()
    .enumerate()
    {
        let (file, cli) = if index % 2 == 0 {
            (*invalid, ORIGIN)
        } else {
            (ORIGIN, *invalid)
        };
        let config = json!({
            "listen": "127.0.0.1:0", "static_dir": "public", "data_dir":".", "dev_origins": [ORIGIN, file],
        });
        fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
        let output = Command::new(SERVER)
            .current_dir(dir.path())
            .env("CF_ROW_SIGNING_SEED_FILE", "seed")
            .args(["--dev-origin", cli, "server.json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            error.contains("Invalid development origin"),
            "{invalid:?} {error}"
        );
        assert!(!error.contains("password"));
    }
}

#[test]
fn configured_origins_still_require_a_loopback_listener_for_development() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("seed"), [99; 32]).unwrap();
    fs::create_dir_all(dir.path().join("public")).unwrap();
    let config = json!({
        "listen": "0.0.0.0:0", "static_dir": "public", "data_dir":".", "dev_origins": [ORIGIN],
    });
    fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
    let output = Command::new(SERVER)
        .current_dir(dir.path())
        .env("CF_ROW_SIGNING_SEED_FILE", "seed")
        .arg("server.json")
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("require a loopback listener")
    );
}
