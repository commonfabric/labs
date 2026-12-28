//! Exercises development and host origins against the row-server binary over
//! loopback TCP.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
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
        Self::launch(
            json!({"dev_origins": [ORIGIN, "http://[::1]:9000"]}),
            &[
                "--dev-origin",
                "https://other.example",
                "--dev-origin",
                "http://localhost:3000",
            ],
            &[],
        )
    }

    /// Starts the binary with `settings` merged into a loopback configuration.
    fn launch(settings: serde_json::Value, args: &[&str], env: &[(&str, &str)]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        fs::create_dir_all(dir.path().join("public")).unwrap();
        fs::write(dir.path().join("seed"), [99; 32]).unwrap();
        fs::write(dir.path().join("creation.json"), r#"{"creators":{}}"#).unwrap();
        let mut config = json!({"data_dir":"."});
        config["listen"] = json!("127.0.0.1:0");
        config["static_dir"] = json!("public");
        for (key, value) in settings.as_object().unwrap() {
            config[key] = value.clone();
        }
        fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
        let child = Command::new(SERVER)
            .current_dir(dir.path())
            .env("CF_SIGNING_SEED_FILE", "seed")
            .envs(env.iter().copied())
            .args(args)
            .arg("server.json")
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
        self.upgrade_with(host, origin.as_slice())
    }

    /// Sends one Origin header for each entry of `origins`.
    fn upgrade_with(&self, host: &str, origins: &[&str]) -> Result<WebSocket<TcpStream>, u16> {
        self.upgrade_at(&self.ws, host, origins)
    }

    /// Opens a socket at `path` with exactly the given Host and Origin headers.
    fn upgrade_at(
        &self,
        path: &str,
        host: &str,
        origins: &[&str],
    ) -> Result<WebSocket<TcpStream>, u16> {
        let mut request = format!("ws://{}{}", self.address, path)
            .into_client_request()
            .unwrap();
        let headers = request.headers_mut();
        headers.insert("host", host.parse().unwrap());
        headers.insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
        for origin in origins {
            headers.append("origin", origin.parse().unwrap());
        }
        match client(request, TcpStream::connect(self.address).unwrap()) {
            Ok((socket, _)) => Ok(socket),
            Err(HandshakeError::Failure(Error::Http(response))) => Err(response.status().as_u16()),
            Err(error) => panic!("WebSocket handshake failed: {error}"),
        }
    }

    /// Sends one HTTP/1.1 request with exactly the given Host and Origin
    /// headers, and reads the whole reply.
    fn request(&self, method: &str, path: &str, host: &str, origins: &[&str]) -> Reply {
        let mut stream = TcpStream::connect(self.address).unwrap();
        let mut head = format!("{method} {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n");
        for origin in origins {
            head.push_str(&format!("Origin: {origin}\r\n"));
        }
        if method == "OPTIONS" {
            head.push_str("Access-Control-Request-Method: POST\r\n");
            head.push_str("Access-Control-Request-Headers: authorization, x-cf-space\r\n");
        }
        head.push_str("\r\n");
        stream.write_all(head.as_bytes()).unwrap();
        let mut text = String::new();
        stream.read_to_string(&mut text).unwrap();
        let (head, body) = text.split_once("\r\n\r\n").unwrap();
        let mut lines = head.split("\r\n");
        let status = lines
            .next()
            .unwrap()
            .split(' ')
            .nth(1)
            .unwrap()
            .parse()
            .unwrap();
        let headers = lines
            .map(|line| {
                let (name, value) = line.split_once(':').unwrap();
                (name.to_ascii_lowercase(), value.trim().to_owned())
            })
            .collect();
        Reply {
            status,
            headers,
            body: body.to_owned(),
        }
    }
}

/// A raw HTTP reply, with header names in lowercase.
struct Reply {
    status: u16,
    headers: Vec<(String, String)>,
    body: String,
}

impl Reply {
    /// Every value of one header, in the order sent.
    fn all(&self, name: &str) -> Vec<&str> {
        self.headers
            .iter()
            .filter(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
            .collect()
    }

    /// Whether a cache must key this reply on the request's origin.
    fn varies_by_origin(&self) -> bool {
        self.all("vary")
            .iter()
            .flat_map(|value| value.split(','))
            .any(|token| token.trim().eq_ignore_ascii_case("origin"))
    }
}

/// The document that holds a guest is the same on every deployment, and its
/// origin is opaque however a browser opens it.
#[test]
fn t_client_16_serves_the_document_that_holds_a_guest_with_an_opaque_origin() {
    let server = Server::start();
    let reply = server.request("GET", "/.guest", AUTHORITY, &[]);
    assert_eq!(reply.status, 200);
    assert_eq!(reply.all("content-type"), ["text/html;charset=utf-8"]);
    assert_eq!(
        reply.all("content-security-policy"),
        ["sandbox allow-scripts allow-pointer-lock"]
    );
    for directive in [
        "default-src 'none'",
        "connect-src 'none'",
        "frame-src 'none'",
    ] {
        assert!(reply.body.contains(directive), "{directive}");
    }
}

/// Answers the challenge with an unchained `open` signed over `authority`.
fn open(socket: &mut WebSocket<TcpStream>, authority: &str) -> Control {
    let message = socket.read().unwrap();
    let Control::Challenge {
        nonce, identity, ..
    } = Control::decode(&message.into_data()).unwrap()
    else {
        panic!("Expected a challenge")
    };
    let key = SigningKey::from_seed(&[1; 32]);
    let open = Control::Open(Open {
        kind: ClientKind::Row,
        keys: vec![],
        signing_key: key.public_key().to_vec(),
        signature: commonfabric_core_server::lifecycle::open_proof(
            &key, &nonce, &identity, authority,
        )
        .unwrap(),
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
    Control::decode(&socket.read().unwrap().into_data()).unwrap()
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
        let authority = origin.split_once("://").unwrap().1;
        assert!(matches!(
            open(&mut socket, authority),
            Control::Welcome { .. }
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
        "https://*.ts.net",
        "http://*.private-net.ts.net",
        "https://*.private-net.ts.net:443",
        "https://*.nested.private-net.ts.net",
        "https://*.Private-net.ts.net",
        "https://*.*.ts.net",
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
            .env("CF_SIGNING_SEED_FILE", "seed")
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
        .env("CF_SIGNING_SEED_FILE", "seed")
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

const HOST_ORIGIN: &str = "https://cfs.example.ts.net";
const LOCAL_HOST_ORIGIN: &str = "http://127.0.0.1:5173";

/// The environment supplies exact origins and one HTTPS tailnet beside a development origin.
fn host_server() -> Server {
    Server::launch(
        json!({"host_origins": ["https://unused.example"]}),
        &["--dev-origin", "http://localhost:3000"],
        &[(
            "CF_HOST_ORIGINS",
            &json!([
                HOST_ORIGIN,
                LOCAL_HOST_ORIGIN,
                "https://*.private-net.ts.net",
                "http://[::ffff:7f00:1]:9000"
            ])
            .to_string(),
        )],
    )
}

/// The routes a host's page reads from its own origin, and the session
/// routes that keep refusing every request from another origin.
const SHARED: [&str; 8] = [
    "/spaces/00/plans/01/files/images/icon.png",
    "/.well-known/cf-server",
    "/build-manifest.json",
    "/assets/00/main.js",
    "/api/upload",
    "/api/upload/address",
    "/api/fetch",
    "/spaces/00/api/bootstrap",
];

#[test]
fn a_tailnet_requires_an_explicit_rule_and_cannot_overlap_a_development_origin() {
    let server = Server::start();
    let address = server.address.to_string();
    let machine = "https://mac.private-net.ts.net";
    assert_eq!(server.upgrade(&address, Some(machine)).unwrap_err(), 403);
    assert_eq!(
        server
            .request("GET", "/.well-known/cf-server", &address, &[machine])
            .status,
        403
    );
    for origin in [
        machine,
        "https://MAC.private-net.ts.net",
        "https://mac.private-net.ts.net:0443",
    ] {
        let dev = vec![origin.to_owned()];
        let hosts = vec!["https://*.private-net.ts.net".to_owned()];
        assert!(
            test_auth()
                .with_host_origins(hosts.clone())
                .unwrap()
                .with_dev_origins(dev.clone())
                .is_err(),
            "{origin}"
        );
        assert!(
            test_auth()
                .with_dev_origins(dev)
                .unwrap()
                .with_host_origins(hosts)
                .is_err(),
            "{origin}"
        );
    }
    test_auth()
        .with_host_origins(vec!["https://*.private-net.ts.net".into()])
        .unwrap()
        .with_dev_origins(vec!["https://mac.private-net.ts.net:9900".into()])
        .unwrap();
}

fn test_auth() -> commonfabric_core_server::auth::Auth {
    commonfabric_core_server::auth::Auth::new(SigningKey::from_seed(&[99; 32]), Default::default())
        .unwrap()
}

#[test]
fn a_second_tailnet_is_refused_even_when_configured_separately() {
    let hosts = vec!["https://*.private-net.ts.net".to_owned()];
    let auth = test_auth()
        .with_host_origins(hosts.clone())
        .unwrap()
        .with_host_origins(hosts)
        .unwrap();
    assert!(
        auth.with_host_origins(vec!["https://*.other.ts.net".into()])
            .is_err()
    );
}

#[test]
fn a_listed_host_origin_opens_a_session_bound_to_the_server_authority() {
    let server = host_server();
    let address = server.address.to_string();
    for origin in [
        HOST_ORIGIN,
        LOCAL_HOST_ORIGIN,
        "https://mac.private-net.ts.net",
        "https://vm-2.private-net.ts.net",
    ] {
        let mut socket = server.upgrade(&address, Some(origin)).unwrap();
        assert!(matches!(
            open(&mut socket, &address),
            Control::Welcome { .. }
        ));
        // The page signs the server's authority, which it connects to, and
        // not its own.
        let mut socket = server.upgrade(&address, Some(origin)).unwrap();
        let own = origin.split_once("://").unwrap().1;
        assert!(matches!(open(&mut socket, own), Control::Refused { .. }));
        // A listed origin names the page, not a name of this server.
        assert_eq!(server.upgrade(own, Some(origin)).unwrap_err(), 403);

        let reply = server.request("GET", "/.well-known/cf-server", &address, &[origin]);
        assert_eq!(reply.status, 200);
        assert_eq!(reply.all("access-control-allow-origin"), [origin]);
        assert!(reply.varies_by_origin());
        let mut body: serde_json::Value = serde_json::from_str(&reply.body).unwrap();
        commonfabric_core_server::lifecycle::verify_description(&address, &mut body).unwrap();

        for path in SHARED {
            let method = if path.starts_with("/api/") {
                "POST"
            } else {
                "GET"
            };
            let reply = server.request(method, path, &address, &[origin]);
            assert_eq!(reply.all("access-control-allow-origin"), [origin], "{path}");
            assert_eq!(reply.all("access-control-expose-headers"), ["retry-after"]);
            assert!(reply.varies_by_origin(), "{path}");
            let preflight = server.request("OPTIONS", path, &address, &[origin]);
            assert_eq!(preflight.status, 204, "{path}");
            assert_eq!(preflight.all("access-control-allow-origin"), [origin]);
            assert_eq!(preflight.all("access-control-allow-methods"), [method]);
            assert_eq!(
                preflight.all("access-control-allow-headers"),
                ["authorization, content-type, x-cf-space"]
            );
        }
        // A development origin is a proxy for this server, so its pages are
        // same-origin and get no access headers.
        for path in SHARED {
            let reply = server.request("GET", path, &address, &["http://localhost:3000"]);
            assert!(
                reply.all("access-control-allow-origin").is_empty(),
                "{path}"
            );
        }
        // The compile socket is not for a host's page.
        assert_eq!(
            server
                .upgrade_at("/api/compile", &address, &[origin])
                .unwrap_err(),
            400
        );
        // Nothing else is shared, the socket included.
        for path in ["/ws", "/api/compile", "/health", "/operator/wake-followers"] {
            let reply = server.request("OPTIONS", path, &address, &[origin]);
            assert!(
                reply.all("access-control-allow-origin").is_empty(),
                "{path}"
            );
        }
    }
}

#[test]
fn a_request_without_an_origin_keeps_working_without_access_headers() {
    let server = host_server();
    let address = server.address.to_string();
    let mut socket = server.upgrade(&address, None).unwrap();
    assert!(matches!(
        open(&mut socket, &address),
        Control::Welcome { .. }
    ));
    assert!(server.upgrade_at("/api/compile", &address, &[]).is_ok());
    let reply = server.request("GET", "/.well-known/cf-server", &address, &[]);
    assert_eq!(reply.status, 200);
    assert!(reply.all("access-control-allow-origin").is_empty());
    assert!(reply.varies_by_origin());
}

#[test]
fn refuses_unlisted_duplicate_and_nearly_matching_host_origins() {
    let server = host_server();
    let address = server.address.to_string();
    for origins in [
        &["https://evil.example"][..],
        &["https://private-net.ts.net"],
        &["https://.private-net.ts.net"],
        &["https://a.b.private-net.ts.net"],
        &["https://vm.private-net.ts.net.example"],
        &["https://vm.other-net.ts.net"],
        &["https://vm.private-net.ts.net:9900"],
        &["https://vm.private-net.ts.net:443"],
        &["http://vm.private-net.ts.net"],
        &["https://vm.private-net.ts.net/"],
        &["https://*.private-net.ts.net"],
        &["https://VM.private-net.ts.net"],
        &["https://-vm.private-net.ts.net"],
        &[
            "https://vm.private-net.ts.net",
            "https://vm.private-net.ts.net",
        ],
        // The environment replaces the file's list.
        &["https://unused.example"],
        &["http://cfs.example.ts.net"],
        &["https://cfs.example.ts.net:8443"],
        &["https://cfs.example.ts.net:443"],
        &["https://cfs.example.ts.net.evil.com"],
        &["https://evil.cfs.example.ts.net"],
        &["https://xcfs.example.ts.net"],
        &["https://cfs.example.ts.ne"],
        &["https://CFS.example.ts.net"],
        &["https://cfs.example.ts.net/"],
        &["https://cfs.example.ts.net."],
        &["http://127.0.0.1:5174"],
        &["https://127.0.0.1:5173"],
        &["http://localhost:5173"],
        &["null"],
        &[HOST_ORIGIN, HOST_ORIGIN],
        &[HOST_ORIGIN, "https://evil.example"],
        &["https://evil.example", HOST_ORIGIN],
    ] {
        assert_eq!(
            server.upgrade_with(&address, origins).unwrap_err(),
            403,
            "{origins:?}"
        );
        let reply = server.request("GET", "/.well-known/cf-server", &address, origins);
        assert_eq!(reply.status, 403, "{origins:?}");
        for path in SHARED {
            for method in ["GET", "POST", "OPTIONS"] {
                let reply = server.request(method, path, &address, origins);
                assert!(
                    reply.all("access-control-allow-origin").is_empty(),
                    "{method} {path} {origins:?}"
                );
                assert_ne!(reply.status, 204, "{method} {path} {origins:?}");
            }
        }
    }
}

#[test]
fn rejects_host_origins_a_browser_never_sends_before_opening_the_server() {
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("seed"), [99; 32]).unwrap();
    fs::create_dir_all(dir.path().join("public")).unwrap();
    for invalid in [
        "*",
        "https://*.example",
        "https://*.ts.net",
        "http://*.private-net.ts.net",
        "https://*.private-net.ts.net:443",
        "https://*.nested.private-net.ts.net",
        "https://*.Private-net.ts.net",
        "https://*.*.ts.net",
        "https://host/",
        "https://host/path",
        "https://user@host",
        "https://Host",
        "HTTPS://host",
        "https://host:443",
        "http://host:80",
        "http://[0:0:0:0:0:0:0:1]:8080",
        "http://[::ffff:127.0.0.1]:8080",
        "http://0x7f.1:8080",
        "http://127.0.0.1.:8080",
        "http://host:08080",
        "http://host:0",
        "ftp://host",
        "null",
        "",
    ] {
        let config = json!({
            "listen": "127.0.0.1:0", "static_dir": "public", "data_dir": ".",
            "host_origins": [HOST_ORIGIN, invalid],
        });
        fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
        let output = Command::new(SERVER)
            .current_dir(dir.path())
            .env("CF_SIGNING_SEED_FILE", "seed")
            .arg("server.json")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{invalid:?}");
        let error = String::from_utf8(output.stderr).unwrap();
        assert!(
            error.contains("Invalid host origin #2"),
            "{invalid:?} {error}"
        );
    }
    for listed in [HOST_ORIGIN, "https://*.example.ts.net"] {
        let config = json!({
            "listen": "127.0.0.1:0", "static_dir": "public", "data_dir": ".",
            "host_origins": [listed],
        });
        fs::write(dir.path().join("server.json"), config.to_string()).unwrap();
        let output = Command::new(SERVER)
            .current_dir(dir.path())
            .env("CF_SIGNING_SEED_FILE", "seed")
            .args(["--dev-origin", HOST_ORIGIN, "server.json"])
            .output()
            .unwrap();
        assert!(!output.status.success());
        assert!(
            String::from_utf8(output.stderr)
                .unwrap()
                .contains("also a development origin")
        );
    }
}
