//! Exercises development origins against the row-server binary over loopback TCP.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::{SocketAddr, TcpStream},
    process::{Child, Command, Stdio},
};

use commonfabric_core_identity::verify_principal_signature;
use commonfabric_core_server::auth::{Challenge, PROTOCOL};
use serde_json::{Value, json};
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
    fn start(multi: bool) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir(dir.path().join("public")).unwrap();
        let space = "01".repeat(32);
        let mut config = if multi {
            json!({
                "plans_dir": ".",
                "spaces": [{
                    "space_id": space,
                    "sqlite_path": "space.sqlite",
                    "plan_hash": "02".repeat(32)
                }]
            })
        } else {
            json!({"space": space, "database": "space.sqlite"})
        };
        config["listen"] = json!("127.0.0.1:0");
        config["static_dir"] = json!("public");
        config["dev_origins"] = json!([ORIGIN, "http://[::1]:9000"]);
        fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
        let child = Command::new(SERVER)
            .current_dir(dir.path())
            .args([
                "--dev-principals",
                "1",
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
            ws: if multi {
                format!("/spaces/{space}/ws")
            } else {
                "/ws".into()
            },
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

    fn sign(
        &self,
        path: &str,
        host: Option<&str>,
        origin: Option<&str>,
        challenge: &str,
    ) -> (u16, String) {
        let mut stream = TcpStream::connect(self.address).unwrap();
        let host = host.map_or(String::new(), |h| format!("Host: {h}\r\n"));
        let origin = origin.map_or(String::new(), |o| format!("Origin: {o}\r\n"));
        write!(
            stream,
            "POST {path} HTTP/1.1\r\n{host}{origin}Connection: close\r\n\
             Content-Type: application/json\r\nContent-Length: {}\r\n\r\n{challenge}",
            challenge.len()
        )
        .unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        let (headers, body) = response.split_once("\r\n\r\n").unwrap();
        (
            headers.split_whitespace().nth(1).unwrap().parse().unwrap(),
            body.to_owned(),
        )
    }
}

#[test]
fn both_modes_sign_websocket_challenges_with_preserved_and_rewritten_hosts() {
    for multi in [false, true] {
        let server = Server::start(multi);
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
            let challenge = message.to_text().unwrap();
            let issued: Challenge = serde_json::from_str(challenge).unwrap();
            let bytes = issued.signing_bytes(&issued.server).unwrap();
            let sign = |path| {
                let (status, body) = server.sign(path, Some(host), Some(origin), challenge);
                assert_eq!(status, 200, "{host} {origin}");
                let response: Value = serde_json::from_str(&body).unwrap();
                let proof = response["proof"].as_str().unwrap();
                let (signer, signature) = proof
                    .strip_prefix(&format!("cf-auth.{}.", issued.nonce))
                    .unwrap()
                    .split_once('.')
                    .unwrap();
                verify_principal_signature(signer, &bytes, &hex::decode(signature).unwrap())
                    .unwrap();
                signer.to_owned()
            };
            assert_eq!(sign("/dev/sign"), sign("/auth/dev/0"));
        }
    }
}

#[test]
fn rejects_unlisted_origins_and_hosts_unrelated_to_the_matching_origin() {
    let server = Server::start(false);
    let address = server.address.to_string();
    let mut socket = server.upgrade(AUTHORITY, Some(ORIGIN)).unwrap();
    let message = socket.read().unwrap();
    let challenge = message.to_text().unwrap();
    for (host, origin) in [
        (address.as_str(), Some("https://evil.example")),
        (&address, Some("http://example.ts.net:8090")),
        (&address, Some("https://example.ts.net:8090.evil.com")),
        (&address, Some("https://example.ts.net:8091")),
        (&address, Some("https://EXAMPLE.ts.net:8090")),
        (&address, Some("https://example.ts.net:8090/")),
        (&address, None),
        (AUTHORITY, None),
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
        for path in ["/dev/sign", "/auth/dev/0"] {
            assert_eq!(
                server.sign(path, Some(host), origin, challenge).0,
                403,
                "{host} {origin:?}"
            );
        }
    }
    assert_eq!(
        server.sign("/dev/sign", None, Some(ORIGIN), challenge).0,
        200
    );
    for (host, origin) in [
        (None, format!("http://{address}")),
        (
            Some(AUTHORITY),
            format!("{ORIGIN}\r\nOrigin: https://evil.example"),
        ),
        (
            Some("example.ts.net:8090\r\nHost: other.example"),
            ORIGIN.to_owned(),
        ),
    ] {
        assert_eq!(
            server.sign("/dev/sign", host, Some(&origin), challenge).0,
            403
        );
    }
}

#[test]
fn rejects_invalid_cli_and_file_origins_before_opening_the_server() {
    let dir = tempfile::tempdir().unwrap();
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
            "listen": "127.0.0.1:0", "static_dir": "missing", "space": "01",
            "database": "space.sqlite", "dev_origins": [ORIGIN, file],
        });
        fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
        let output = Command::new(SERVER)
            .current_dir(dir.path())
            .args(["--dev-principals", "1", "--dev-origin", cli, "server.json"])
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
    let config = json!({
        "listen": "0.0.0.0:0", "static_dir": "missing", "space": "01",
        "database": "space.sqlite", "dev_origins": [ORIGIN],
    });
    fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
    let output = Command::new(SERVER)
        .current_dir(dir.path())
        .args(["--dev-principals", "1", "server.json"])
        .output()
        .unwrap();
    assert!(!output.status.success());
    assert!(
        String::from_utf8(output.stderr)
            .unwrap()
            .contains("require a loopback listener")
    );
}
