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
        stream
    }

    async fn serve(&self, replies: &[&str], max: usize) -> Result<ToolOutcome, Error> {
        let replies: Vec<Vec<u8>> = replies
            .iter()
            .map(|reply| reply.as_bytes().to_vec())
            .collect();
        self.serve_bytes(&replies, max, None).await
    }

    async fn serve_bytes(
        &self,
        replies: &[Vec<u8>],
        max: usize,
        pictures: Option<&dyn Files>,
    ) -> Result<ToolOutcome, Error> {
        let serve = async {
            for reply in replies {
                let mut stream = self.request().await;
                stream.write_all(b"HTTP/1.1 ").await.unwrap();
                stream.write_all(reply).await.unwrap();
            }
        };
        tokio::time::timeout(Duration::from_secs(5), async {
            tokio::join!(fetch(self, URL.into(), max, pictures), serve).0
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
            matches!(
                fetch(&stub, URL.into(), 100, None).await,
                Err(Error::Blocked)
            ),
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
            matches!(
                fetch(&stub, url.into(), 100, None).await,
                Err(Error::Blocked)
            ),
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
            redirects: vec![],
            anonymous: true,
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
    let origin = URL.split('/').take(3).collect::<Vec<_>>().join("/");
    let mut caveated = private.clone();
    caveated.extend(kernel::web_page_caveats(&origin));
    assert_eq!(
        label.confidentiality, caveated,
        "both caveats of the page's origin"
    );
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
    assert_eq!(
        out.origin.unwrap().origin,
        IngestSource::UrlFetch {
            url: URL.into(),
            redirects: vec![],
            anonymous: true,
            final_url: "http://bread.example/rye".into()
        }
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
            .outcome()
            .unwrap();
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
            web.run(&stub, &id, Timestamp(u64::MAX), &stop, &input, None),
            server
        );
        assert_eq!(
            out.unwrap().disposition,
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

/// The files of a session, in memory.
#[derive(Default)]
struct Memory(Mutex<Vec<(Vec<u8>, Option<String>)>>);

impl Files for Memory {
    fn put(
        &self,
        bytes: Vec<u8>,
        media_type: Option<String>,
    ) -> BoxFuture<'_, Result<harness_records::FileRef, Fault>> {
        Box::pin(async move {
            let file = harness_records::FileRef {
                digest: Digest::of(&bytes),
                bytes: bytes.len() as u64,
                media_type: media_type.clone(),
            };
            self.0.lock().unwrap().push((bytes, media_type));
            Ok(file)
        })
    }

    fn read(&self, _: &Digest) -> Result<Vec<u8>, Fault> {
        unreachable!("the web provider reads no file")
    }
}

fn reply(head: &str, body: &[u8]) -> Vec<u8> {
    [head.as_bytes(), body].concat()
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nIHDR";

#[tokio::test]
async fn a_saved_picture_is_a_file_of_the_session_with_its_origin_and_a_handle() {
    let stub = Stub::new(vec![vec![PUBLIC]; 2]).await;
    let files = Memory::default();
    let outcome = stub
        .serve_bytes(
            &[
                reply("302 Found\r\nLocation: /picture\r\n\r\n", b""),
                // The declared type is not what decides.
                reply("200 OK\r\nContent-Type: text/plain\r\n\r\n", PNG),
            ],
            PNG.len(),
            Some(&files),
        )
        .await
        .unwrap();
    let digest = Digest::of(PNG);
    assert_eq!(outcome.disposition, Disposition::Ok);
    assert_eq!(
        *files.0.lock().unwrap(),
        [(PNG.to_vec(), Some("image/png".into()))]
    );
    let origin = outcome.origin.unwrap();
    assert_eq!(
        origin.origin,
        IngestSource::UrlFetch {
            url: URL.into(),
            // The one redirect's target is the address that answered.
            redirects: Vec::new(),
            anonymous: true,
            final_url: "http://bread.example/picture".into()
        }
    );
    assert_eq!(origin.value_digest, digest);
    assert!(matches!(outcome.raw, Some(Content::File(ref file)) if file.digest == digest));
    assert_eq!(
        outcome.referents,
        [Referent {
            identity: digest.as_str().into(),
            kind: FILE_KIND.into(),
            space: None,
            label: None,
            shape: "image/png".into(),
        }]
    );
    let view = outcome.view.unwrap();
    assert!(view.text.contains(&Span::Referent(0)));
    assert_eq!(
        view.attachments,
        [Attachment {
            digest,
            media_type: "image/png".into(),
            bytes: PNG.len() as u64,
        }]
    );
    assert!(!serde_json::to_string(&view).unwrap().contains("IHDR"));
}

#[tokio::test]
async fn only_a_picture_format_is_saved_and_only_from_a_successful_reply() {
    for body in [
        &b"<svg xmlns='http://www.w3.org/2000/svg'><script/></svg>"[..],
        b"plain text",
    ] {
        let files = Memory::default();
        let error = Stub::new(vec![vec![PUBLIC]])
            .await
            .serve_bytes(
                &[reply("200 OK\r\nContent-Type: image/svg+xml\r\n\r\n", body)],
                body.len(),
                Some(&files),
            )
            .await
            .unwrap_err();
        assert!(matches!(error, Error::Type));
        assert!(files.0.lock().unwrap().is_empty());
    }
    // An unsuccessful reply fails with its status, whatever its body holds,
    // and states the origin of the body it does not save (TOOL-28).
    for (head, body) in [
        ("404 Not Found\r\nContent-Type: image/png\r\n\r\n", PNG),
        (
            "403 Forbidden\r\nContent-Type: text/html\r\n\r\n",
            &b"<p>no</p>"[..],
        ),
    ] {
        let files = Memory::default();
        let outcome = Stub::new(vec![vec![PUBLIC]])
            .await
            .serve_bytes(&[reply(head, body)], body.len(), Some(&files))
            .await
            .unwrap();
        assert!(matches!(
            outcome.disposition,
            Disposition::Failed {
                correctable: true,
                ..
            }
        ));
        assert_eq!(outcome.origin.unwrap().value_digest, Digest::of(body));
        assert!(outcome.raw.is_none() && outcome.referents.is_empty());
        assert!(files.0.lock().unwrap().is_empty());
    }
}

#[tokio::test]
async fn a_picture_may_be_larger_than_text_but_not_without_bound() {
    let web = Web {
        active: Mutex::new(Some(BTreeMap::new())),
    };
    let stub = Stub::new(vec![]).await;
    // The deadline has passed, so a call the bounds admit times out.
    for (input, saving, refused) in [
        (json!({"url":URL,"maxBytes":MAX_BYTES + 1}), false, true),
        (
            json!({"url":URL,"maxBytes":MAX_PICTURE_BYTES + 1}),
            true,
            true,
        ),
        (json!({"url":URL,"maxBytes":0}), true, true),
        (json!({"url":URL,"maxBytes":MAX_BYTES + 1}), true, false),
        (json!({"url":URL,"maxBytes":MAX_BYTES}), false, false),
    ] {
        let files = Memory::default();
        let pictures: Option<&dyn Files> = saving.then_some(&files);
        let out = web
            .run(
                &stub,
                &"call".into(),
                Timestamp(0),
                &Canceled::new(),
                &input,
                pictures,
            )
            .await
            .unwrap();
        assert_eq!(
            matches!(&out.disposition, Disposition::Refused { class } if class.as_str() == "size"),
            refused,
            "{input}"
        );
    }
}

#[tokio::test]
async fn the_time_a_reply_is_received_is_after_it_was_sent() {
    let stub = Stub::new(vec![vec![PUBLIC]]).await;
    let body = "fresh";
    let sent = Mutex::new(None);
    let serve = async {
        let mut stream = stub.request().await;
        tokio::time::sleep(Duration::from_millis(20)).await;
        *sent.lock().unwrap() = Some(OffsetDateTime::now_utc());
        let reply = format!("HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n{body}");
        stream.write_all(reply.as_bytes()).await.unwrap();
    };
    let (outcome, ()) = tokio::join!(fetch(&stub, URL.into(), body.len(), None), serve);
    let received = outcome.unwrap().origin.unwrap().received_at;
    let received = OffsetDateTime::parse(&received, &Rfc3339).unwrap();
    assert!(received >= sent.lock().unwrap().unwrap());
}

#[tokio::test]
async fn saving_a_picture_is_not_repeatable() {
    use harness_records::{Profile, SecretDigest, SessionId};
    let profile: Profile = serde_json::from_str(include_str!(
        "../../records/examples/Profile.assistant.json"
    ))
    .unwrap();
    let profile = profile.map_secrets(|secret| SecretDigest {
        digest: Digest::of(secret.value.as_bytes()),
    });
    let entry = ProviderEntry {
        name: "web".into(),
        source: ProviderSource::BuiltIn {
            provider: "web".into(),
            settings: Default::default(),
        },
        trust: TrustKind::LabeledByOrigin,
        required: true,
        tools: vec![ToolName::new(SAVE_PICTURE).unwrap()],
        default_label: None,
        mediator: None,
        destination: Some(Destination::OpenInternet {}),
    };
    let web = Web {
        active: Default::default(),
    };
    let described = web
        .open(Opening {
            session: &SessionId::from("ses_1"),
            profile: &profile,
            entry: &entry,
            workspace: "/",
            parent: None,
        })
        .await
        .unwrap();
    // A save sent again would fetch the address again and keep what it
    // received then beside what it kept the first time.
    assert_eq!(described[0].descriptor.effect, ToolEffect::Change);
    assert_eq!(described[0].descriptor.repeatable_for_ms, None);
}
