use super::*;
use std::{collections::VecDeque, net::SocketAddr};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
};

const URL: &str = "http://bread.example/loaves";
const PUBLIC: &str = "93.184.216.34";

struct Stub {
    answers: Mutex<VecDeque<Vec<&'static str>>>,
    sockets: Mutex<Vec<SocketAddr>>,
    listener: TcpListener,
}

impl Stub {
    async fn new(answers: Vec<Vec<&'static str>>) -> Self {
        Self {
            answers: Mutex::new(answers.into()),
            sockets: Default::default(),
            listener: TcpListener::bind("127.0.0.1:0").await.unwrap(),
        }
    }

    async fn request(&self) -> TcpStream {
        self.head().await.0
    }

    /// Accepts a request, and returns its lowercase head too.
    async fn head(&self) -> (TcpStream, String) {
        let (mut stream, _) = self.listener.accept().await.unwrap();
        let mut bytes = vec![];
        while !bytes.ends_with(b"\r\n\r\n") {
            bytes.push(stream.read_u8().await.unwrap());
        }
        let text = String::from_utf8(bytes).unwrap().to_lowercase();
        assert!(text.starts_with("get /"));
        assert!(text.contains("host: bread.example"));
        assert!(
            !text.contains("authorization")
                && !text.contains("cookie")
                && !text.contains("referer")
        );
        (stream, text)
    }

    async fn serve(&self, replies: &[&str], max: usize) -> Result<ToolOutcome, Error> {
        let serve = async {
            for reply in replies {
                let mut stream = self.request().await;
                stream
                    .write_all(format!("HTTP/1.1 {reply}").as_bytes())
                    .await
                    .unwrap();
            }
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(fetch(self, URL.into(), max), serve).0
        })
        .await
        .unwrap()
    }
}

impl network::Network for Stub {
    async fn resolve(&self, _: &str, port: u16) -> Result<Vec<SocketAddr>, Error> {
        Ok(self
            .answers
            .lock()
            .unwrap()
            .pop_front()
            .expect("unexpected lookup")
            .iter()
            .map(|ip| SocketAddr::new(ip.parse().unwrap(), port))
            .collect())
    }
    async fn connect(&self, address: SocketAddr) -> Result<TcpStream, Error> {
        assert_eq!(address.ip().to_string(), PUBLIC);
        self.sockets.lock().unwrap().push(address);
        Ok(TcpStream::connect(self.listener.local_addr().unwrap())
            .await
            .unwrap())
    }
}

#[tokio::test]
async fn t_tool_8_every_answer_must_be_public() {
    for ip in [
        "::1",
        "::",
        "127.0.0.1",
        "0.0.0.0",
        "10.2.3.4",
        "192.168.0.1",
        "172.31.1.1",
        "169.254.169.254",
        "168.63.129.16",
        "100.100.100.200",
        "fc00::1",
        "fd00:ec2::254",
        "fe80::1",
        "::ffff:127.0.0.1",
        "64:ff9b::a00:1",
        "2002:7f00:1::",
        "224.0.0.1",
        "192.0.2.3",
    ] {
        let stub = Stub::new(vec![vec![PUBLIC, ip]]).await;
        assert!(
            matches!(fetch(&stub, URL.into(), 100).await, Err(Error::Blocked)),
            "{ip}"
        );
        assert!(stub.sockets.lock().unwrap().is_empty());
    }
    let stub = Stub::new(vec![]).await;
    for url in [
        "file:///tmp/f",
        "ftp://bread.example",
        "http://localhost",
        "http://127.1",
        "http://[::1]/",
        "http://169.254.169.254/",
        "https://user:secret@bread.example/",
        "http://bread.example:0/",
    ] {
        assert!(
            matches!(fetch(&stub, url.into(), 100).await, Err(Error::Blocked)),
            "{url}"
        );
    }
}

#[tokio::test]
async fn t_tool_8_dials_the_first_checked_answer_and_stamps_only_the_received_bytes() {
    let stub = Stub::new(vec![vec![PUBLIC], vec!["127.0.0.1"]]).await;
    let body = r#"{"label":"public","origin":"forged"}"#;
    let outcome = stub
        .serve(
            &[&format!(
                "200 OK\r\nContent-Type: application/json\r\nSet-Cookie: secret\r\n\r\n{body}"
            )],
            body.len(),
        )
        .await
        .unwrap();
    assert_eq!(stub.answers.lock().unwrap().len(), 1);
    assert_eq!(stub.sockets.lock().unwrap()[0].port(), 80);
    assert!(!serde_json::to_string(&outcome).unwrap().contains("secret"));
    assert!(outcome.label.is_none());
    let stamp = outcome.origin.unwrap();
    assert_eq!(
        stamp.origin,
        IngestSource::UrlFetch {
            url: URL.into(),
            final_url: URL.into()
        }
    );
    assert_eq!(stamp.value_digest, Digest::of(body.as_bytes()));
    use commonfabric_core_kernel as kernel;
    let private = vec![vec![kernel::Atom::User("staff".into())]];
    let label = kernel::external_ingest_label(
        &stamp.origin.into(),
        &kernel::IngestStamp {
            authenticated_origin: stamp.authenticated.map(Into::into),
            received_at: stamp.received_at,
            value_digest: stamp.value_digest.to_bytes(),
            confidentiality: private.clone(),
        },
    )
    .unwrap();
    assert_eq!(label.confidentiality, private);
    assert!(matches!(
        &label.integrity[..],
        [kernel::IntegrityAtom::ExternalIngest(
            kernel::ExternalIngest::UrlFetch { .. }
        )]
    ));
}

#[tokio::test]
async fn t_tool_8_rechecks_each_redirect_and_bounds_the_chain() {
    for location in [
        "http://127.0.0.1",
        "//169.254.169.254/",
        "file:///tmp/foo",
        "/new",
        "https://user:password@bread.example/",
    ] {
        let stub = Stub::new(vec![vec![PUBLIC], vec!["10.0.0.1"]]).await;
        assert!(
            matches!(
                stub.serve(
                    &[&format!("302 Found\r\nLocation: {location}\r\n\r\n")],
                    100
                )
                .await,
                Err(Error::Blocked)
            ),
            "{location}"
        );
        assert_eq!(stub.sockets.lock().unwrap().len(), 1);
    }
    let redirect = "307 Temporary Redirect\r\nLocation: /rye\r\n\r\n";
    let stub = Stub::new(vec![vec![PUBLIC]; REDIRECTS + 1]).await;
    assert!(matches!(
        stub.serve(&[redirect; REDIRECTS + 1], 100).await,
        Err(Error::Redirect)
    ));
    let stub = Stub::new(vec![vec![PUBLIC]; 2]).await;
    let out = stub
        .serve(
            &[redirect, "200 OK\r\nContent-Type: text/plain\r\n\r\nrye"],
            3,
        )
        .await
        .unwrap();
    let rye = "http://bread.example/rye";
    assert_eq!(
        out.sources,
        [SourceRead::page(rye.into(), Digest::of(b"rye"))]
    );
    assert_eq!(
        out.origin.unwrap().origin,
        IngestSource::UrlFetch {
            url: URL.into(),
            final_url: rye.into()
        }
    );
}

#[tokio::test]
async fn tool_6_a_page_that_answers_with_an_error_is_a_source_too() {
    let stub = Stub::new(vec![vec![PUBLIC]]).await;
    let reply = "404 Not Found\r\nContent-Type: text/plain\r\n\r\nNo rye today";
    let out = stub.serve(&[reply], 100).await.unwrap();
    assert!(matches!(out.disposition, Disposition::Failed { .. }));
    assert_eq!(out.view.unwrap().text, [Span::Text("No rye today".into())]);
    assert_eq!(
        out.sources,
        [SourceRead::page(URL.into(), Digest::of(b"No rye today"))]
    );
}

#[tokio::test]
async fn t_tool_8_rejects_the_whole_response_outside_the_bounds() {
    for reply in [
        "200 OK\r\nContent-Type: application/foo/bar+json\r\n\r\nabc",
        "200 OK\r\nContent-Type: image/png\r\n\r\nfoo",
        "200 OK\r\nContent-Type: text/html\r\nContent-Length: 100\r\n\r\n",
        "200 OK\r\nContent-Type: text/plain\r\nTransfer-Encoding: chunked\r\n\r\n3\r\nabc\r\n1\r\nd\r\n0\r\n\r\n",
        "200 OK\r\nContent-Type: text/plain\r\nContent-Type: image/png\r\n\r\nabc",
        "200 OK\r\nContent-Type: text/plain\r\nContent-Encoding: gzip\r\n\r\nabc",
        "200 OK\r\n\r\nabc",
    ] {
        let error = Stub::new(vec![vec![PUBLIC]])
            .await
            .serve(&[reply], 3)
            .await
            .unwrap_err()
            .outcome();
        assert!(matches!(error.disposition, Disposition::Refused { .. }));
        assert!(error.view.is_none() && error.raw.is_none());
    }
}

#[tokio::test]
async fn cancellation_and_deadline_close_the_inflight_socket() {
    for cancel in [true, false] {
        let stub = Stub::new(vec![vec![PUBLIC]]).await;
        let web = Web {
            active: Mutex::new(Some(BTreeMap::new())),
        };
        let id = "fetch".into();
        let stop = Canceled::new();
        let input = json!({"url":URL,"timeoutMs":5000});
        let server = async {
            let mut stream = stub.request().await;
            if cancel {
                web.cancel(&id).await
            } else {
                tokio::time::pause();
                tokio::time::advance(Duration::from_secs(6)).await;
            }
            assert_eq!(stream.read(&mut [0]).await.unwrap(), 0);
        };
        let (out, ()) = tokio::join!(
            web.run(&stub, &id, Timestamp(u64::MAX), &stop, &input),
            server
        );
        assert_eq!(
            out.disposition,
            Disposition::Failed {
                class: if cancel {
                    Class::interrupted()
                } else {
                    Class::timeout()
                },
                correctable: false
            }
        );
    }
}

#[tokio::test]
async fn a_providers_read_names_the_client_and_returns_other_statuses_without_a_body() {
    let stub = Stub::new(vec![vec![PUBLIC]; 3]).await;
    for (reply, expected) in [
        (
            "200 OK\r\nContent-Type: application/octet-stream\r\n\r\n\0\u{1}",
            (200, b"\0\x01".to_vec()),
        ),
        (
            "301 Moved Permanently\r\nLocation: http://127.0.0.1/\r\n\r\nmoved",
            (301, vec![]),
        ),
        (
            "403 Forbidden\r\nContent-Length: 9\r\n\r\nToo often",
            (403, vec![]),
        ),
    ] {
        let serve = async {
            let (mut stream, head) = stub.head().await;
            assert!(head.contains("user-agent: cf-harness\r\n"));
            stream
                .write_all(format!("HTTP/1.1 {reply}").as_bytes())
                .await
                .unwrap();
        };
        let (read, ()) = tokio::join!(http::read(&stub, URL, "text/plain", 2), serve);
        assert_eq!(read.unwrap(), expected);
    }
}

#[tokio::test]
async fn a_providers_read_stays_within_its_reach() {
    for url in [
        "http://example.org/",
        "https://127.0.0.1/",
        "https://localhost/",
        "https://169.254.169.254/",
        "https://user@example.org/",
    ] {
        assert_eq!(
            read(url, "text/plain", 1, Reach::Internet).await,
            Err(ReadError::Blocked),
            "{url}"
        );
    }
    for url in [
        "https://127.0.0.1/",
        "http://localhost:80/",
        "http://10.0.0.1:80/",
        "http://127.0.0.1:80@example.org/",
        "http://127.0.0.1:0/",
    ] {
        assert_eq!(
            read(url, "text/plain", 1, Reach::Loopback).await,
            Err(ReadError::Blocked),
            "{url}"
        );
    }
}

#[tokio::test]
async fn a_loopback_service_is_read_within_the_callers_bound() {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/loaves", listener.local_addr().unwrap());
    for (reply, expected) in [
        (
            "200 OK\r\nContent-Length: 3\r\n\r\nrye",
            Ok((200, b"rye".to_vec())),
        ),
        (
            "200 OK\r\nContent-Length: 4\r\n\r\nryes",
            Err(ReadError::Size),
        ),
        (
            "404 Not Found\r\nContent-Length: 0\r\n\r\n",
            Ok((404, vec![])),
        ),
        ("not a status\r\n\r\n", Err(ReadError::Unreachable)),
    ] {
        let serve = async {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut head = vec![];
            while !head.ends_with(b"\r\n\r\n") {
                head.push(stream.read_u8().await.unwrap());
            }
            stream
                .write_all(format!("HTTP/1.1 {reply}").as_bytes())
                .await
                .unwrap();
        };
        let (read, ()) = tokio::join!(read(&url, "*/*", 3, Reach::Loopback), serve);
        assert_eq!(read, expected, "{reply}");
    }
    drop(listener);
    let gone = read(&url, "*/*", 3, Reach::Loopback).await;
    assert_eq!(gone, Err(ReadError::Unreachable));
}
