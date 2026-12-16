//! Credentials: the API key of a gateway, the sign-in of the Codex
//! adapter and its renewal, and what binds a session to one of them
//! (AGENT-22, RUN-21, AH-INV-5).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{
    path::Path,
    sync::{Arc, Mutex},
    time::Duration,
};

use harness_kit::{
    gateway::{Gateway as Kit, Respond, Script, StatusReply, Step},
    names::NameTable,
    wire::{ModelReply, WireFormat as KitFormat},
};
use harness_loop::Gateways;
use harness_model::{CredentialState, DevicePoll, ModelGateways, Secret, SignInError, WireFormat};
use harness_records::{Boundary, Class};
use serde_json::{Value, json};
use support::*;

fn codex(replies: Vec<Respond>) -> Kit {
    let steps = replies
        .into_iter()
        .map(|respond| Step {
            format: None,
            capture: Vec::new(),
            hold: false,
            respond,
        })
        .collect();
    let script = Script {
        format: KitFormat::CodexResponses,
        steps,
    };
    Kit::start(script, NameTable::same()).unwrap()
}

fn done() -> Respond {
    Respond::Message(ModelReply {
        text: Some("Done.".into()),
        ..ModelReply::default()
    })
}

/// The time the tests' environment starts at, in milliseconds.
const NOW: u64 = 1_800_000_000_000;

/// A sign-in service that returns the tokens of `made-up-account`, marked
/// with the number of the request, and lasting an hour.
fn sign_in_service() -> Server {
    Server::start(|number, _| {
        json_response(200, &tokens("made-up-account", &number.to_string(), 3600))
    })
}

fn file_text(home: &Path) -> String {
    std::fs::read_to_string(home.join("credentials.json")).unwrap()
}

/// Every secret of a sign-in the tests' services issue.
fn secrets_of(home: &Path) -> Vec<String> {
    let file: Value = serde_json::from_str(&file_text(home)).unwrap();
    let stored = &file["owners"]["alice"][GATEWAY];
    ["access_token", "refresh_token", "account"]
        .iter()
        .map(|name| stored[name].as_str().unwrap().to_owned())
        .collect()
}

#[tokio::test]
async fn a_sign_in_in_a_browser_ends_with_tokens_in_the_credential_file() {
    let service = sign_in_service();
    let kit = codex(vec![done()]);
    let home = tempfile::tempdir().unwrap();
    // The bound is how long the listener of the redirect waits for a
    // connection to send its request.
    let bounds = json!({ "bounds": { "idle_ms": 300, "retry_delay_ms": 10 } });
    let gateways = gateways_in(
        home.path(),
        codex_entry(&kit.url(), &service.url(), bounds),
        keyed(),
    );
    assert_eq!(
        gateways.credential_state(GATEWAY, "alice").unwrap(),
        CredentialState::Absent
    );
    // Before the sign-in, the session is refused before any request.
    let fault = gateways.gateway(&model(), None).err().unwrap();
    assert_eq!(fault.class, Class::configuration());

    let sign_in = gateways.sign_in(GATEWAY).unwrap();
    let authorization = sign_in.authorization().await.unwrap();
    // The listener of the redirect is on the loopback address alone, at a
    // port the sign-in chose, and the redirect names that port.
    let address = authorization.address().unwrap();
    assert!(address.ip().is_loopback(), "{address}");
    let port = address.port();
    let redirect = format!("http://localhost:{port}/auth/callback");
    assert!(
        authorization
            .url
            .starts_with(&format!("{}/oauth/authorize?", service.url()))
    );
    assert!(authorization.url.contains(&format!(
        "redirect_uri=http%3A%2F%2Flocalhost%3A{port}%2Fauth%2Fcallback"
    )));
    let state = authorization
        .url
        .split('&')
        .find_map(|pair| pair.strip_prefix("state="))
        .unwrap()
        .to_owned();

    // The browser comes back. Before the redirect arrive requests that
    // are not this sign-in's redirect: each is refused, none ends the
    // wait, and no response repeats the state.
    let known = state.clone();
    let browser = std::thread::spawn(move || {
        use std::io::{Read as _, Write as _};
        let request = |text: String| {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.write_all(text.as_bytes()).unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };
        let get =
            |target: &str| request(format!("GET {target} HTTP/1.1\r\nhost: localhost\r\n\r\n"));
        // A connection that sends no request is left, and the wait goes
        // on.
        let mut silent = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        let mut left = String::new();
        silent.read_to_string(&mut left).unwrap();
        let refused = vec![
            left,
            get("/auth/callback?code=forged-code&state=not-the-state"),
            get("/auth/callback?code=forged-code"),
            get(&format!("/other?code=forged-code&state={known}")),
            get(&format!(
                "/auth/callback/more?code=forged-code&state={known}"
            )),
            get(&format!("/?code=forged-code&state={known}")),
            request(format!(
                "POST /auth/callback?code=forged-code&state={known} HTTP/1.1\r\nhost: \
                 localhost\r\ncontent-length: 0\r\n\r\n"
            )),
        ];
        let real = get(&format!("/auth/callback?code=made-up-code&state={known}"));
        (refused, real)
    });
    let code = authorization.receive().await.unwrap();
    let (refused, real) = browser.join().unwrap();
    let statuses: Vec<&str> = refused
        .iter()
        .map(|response| response.get(9..12).unwrap_or_default())
        .collect();
    assert_eq!(statuses, ["400", "400", "400", "404", "404", "404", "400"]);
    for response in refused.iter().chain([&real]) {
        assert!(!response.contains(&state), "{response}");
        assert!(!response.contains("forged-code"), "{response}");
        assert!(response.contains("cache-control: no-store"), "{response}");
    }
    assert!(real.starts_with("HTTP/1.1 200"), "{real}");
    assert_eq!(code.expose(), "made-up-code");

    // While the sign-in is open, its port is taken: a second sign-in at
    // the same port does not start.
    let mut taken: Value = codex_entry(&kit.url(), &service.url(), json!({}));
    taken["sign_in"]["callback_port"] = port.into();
    let others = gateways_in(home.path(), taken, keyed());
    let second = others.sign_in(GATEWAY).unwrap().authorization().await;
    assert!(
        matches!(second, Err(SignInError::Callback(_))),
        "{second:?}"
    );

    let tokens = sign_in.exchange(&authorization, &code).await.unwrap();
    assert!(!format!("{tokens:?}").contains("made-up"));
    gateways
        .store_sign_in(GATEWAY, "alice", tokens)
        .await
        .unwrap();

    let exchange = form(&service.seen()[0].body);
    assert_eq!(service.seen()[0].target, "/oauth/token");
    assert_eq!(exchange["grant_type"], "authorization_code");
    assert_eq!(exchange["client_id"], "app_made_up");
    assert_eq!(exchange["code"], "made-up-code");
    assert_eq!(exchange["redirect_uri"], redirect);
    assert_eq!(exchange["code_verifier"].len(), 43);

    assert_eq!(
        gateways.credential_state(GATEWAY, "alice").unwrap(),
        CredentialState::SignIn {
            expires_at_ms: NOW + 3_600_000,
            sign_in_again: false
        }
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt as _;
        let mode = std::fs::metadata(home.path().join("credentials.json"))
            .unwrap()
            .permissions()
            .mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    // A request carries the access token and the account, and names the
    // session.
    let gateway = gateways.gateway(&model(), None).unwrap();
    let support = gateway.support();
    assert_eq!(support.adapter, "codex");
    assert_eq!(support.format, WireFormat::CodexResponses);
    assert_eq!(support.credential.owner, "alice");
    // The account is in the binding as a mark of it, and the source names
    // only the file.
    assert_eq!(support.credential.source, "credential-file");
    let mark = support.credential.account.clone().unwrap();
    assert_eq!(mark.len(), 12);
    assert!(mark.bytes().all(|byte| byte.is_ascii_hexdigit()));
    let secrets = secrets_of(home.path());
    for secret in &secrets {
        assert!(!format!("{support:?}").contains(secret.as_str()));
    }
    Ask::default().send(&*gateway).await.unwrap();
    let request = &kit.recorded()[0];
    let header = |name: &str| {
        request
            .headers
            .iter()
            .find(|(header, _)| header.eq_ignore_ascii_case(name))
            .map(|(_, value)| value.as_str())
    };
    assert_eq!(
        header("authorization"),
        Some(format!("Bearer {}", secrets[0]).as_str())
    );
    assert_eq!(header("chatgpt-account-id"), Some("made-up-account"));
    assert_eq!(header("originator"), Some("cf-harness"));
    assert_eq!(header("openai-beta"), Some("responses=experimental"));
    assert_eq!(header("accept"), Some("text/event-stream"));
    assert_eq!(header("session-id"), Some("session-1"));
    assert_eq!(header("user-agent"), Some("cf-harness"));
    assert_eq!(header("x-client-request-id").map(str::len), Some(36));
    // The entry does not say that its requests carry attribution.
    assert!(header("x-cf-harness-session").is_none());
    let body: Value = serde_json::from_slice(&request.body).unwrap();
    assert_eq!(body["stream"], true);
    assert_eq!(body["store"], false);
    assert_eq!(body["prompt_cache_key"], "session-1");
    assert_eq!(body["reasoning"], json!({ "summary": "auto" }));
    // No refresh was needed: the sign-in service saw the exchange alone.
    assert_eq!(service.seen().len(), 1);
}

#[tokio::test]
async fn a_redirect_of_the_sign_in_that_carries_no_code_ends_the_wait() {
    let service = sign_in_service();
    let kit = codex(Vec::new());
    let home = tempfile::tempdir().unwrap();
    let gateways = gateways_in(
        home.path(),
        codex_entry(&kit.url(), &service.url(), json!({})),
        keyed(),
    );
    let authorization = gateways
        .sign_in(GATEWAY)
        .unwrap()
        .authorization()
        .await
        .unwrap();
    let port = authorization.address().unwrap().port();
    let state = authorization
        .url
        .split('&')
        .find_map(|pair| pair.strip_prefix("state="))
        .unwrap()
        .to_owned();
    // The person refused, and the service says so with the state of this
    // sign-in. A page that does not know the state cannot do the same.
    let browser = std::thread::spawn(move || {
        use std::io::{Read as _, Write as _};
        let get = |target: String| {
            let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
            write!(stream, "GET {target} HTTP/1.1\r\nhost: localhost\r\n\r\n").unwrap();
            let mut response = String::new();
            stream.read_to_string(&mut response).unwrap();
            response
        };
        let forged = get("/auth/callback?error=access_denied&state=not-the-state".into());
        let real = get(format!("/auth/callback?error=access_denied&state={state}"));
        (forged, real)
    });
    let ended = authorization.receive().await;
    let (forged, real) = browser.join().unwrap();
    assert!(forged.starts_with("HTTP/1.1 400"), "{forged}");
    assert!(real.starts_with("HTTP/1.1 400"), "{real}");
    assert_eq!(
        ended.unwrap_err(),
        SignInError::Callback("the redirect carries no code")
    );
    assert!(service.seen().is_empty());
}

#[tokio::test]
async fn a_sign_in_with_a_device_code_waits_until_the_person_entered_the_code() {
    let service = Server::start(|number, seen| match (seen.target.as_str(), number) {
        ("/api/accounts/deviceauth/usercode", _) => json_response(
            200,
            &json!({ "device_auth_id": "made-up-device", "user_code": "ABCD-1234", "interval": "3" }),
        ),
        ("/api/accounts/deviceauth/token", 1) => json_response(
            403,
            &json!({ "error": { "code": "deviceauth_authorization_pending" } }),
        ),
        ("/api/accounts/deviceauth/token", 2) => json_response(404, &json!({})),
        ("/api/accounts/deviceauth/token", 3) => {
            json_response(400, &json!({ "error": "slow_down" }))
        }
        ("/api/accounts/deviceauth/token", _) => json_response(
            200,
            &json!({ "authorization_code": "made-up-device-grant", "code_verifier": "made-up-verifier" }),
        ),
        _ => json_response(200, &tokens("made-up-account", "device", 3600)),
    });
    let home = tempfile::tempdir().unwrap();
    let gateways = gateways_in(
        home.path(),
        codex_entry("http://127.0.0.1:1", &service.url(), json!({})),
        keyed(),
    );
    let sign_in = gateways.sign_in(GATEWAY).unwrap();
    let device = sign_in.device_code().await.unwrap();
    assert_eq!(device.user_code, "ABCD-1234");
    assert_eq!(
        device.verification_url,
        format!("{}/codex/device", service.url())
    );
    assert_eq!(device.interval_ms, 3000);
    assert_eq!(device.lifetime_ms, 900_000);
    assert!(!format!("{device:?}").contains("made-up-device"));

    let mut polls = Vec::new();
    let tokens = loop {
        match sign_in.device_poll(&device).await.unwrap() {
            DevicePoll::Pending { slow_down } => polls.push(slow_down),
            DevicePoll::Signed(tokens) => break tokens,
        }
    };
    assert_eq!(polls, [false, false, true]);
    gateways
        .store_sign_in(GATEWAY, "alice", tokens)
        .await
        .unwrap();
    let seen = service.seen();
    assert_eq!(
        seen[1].json(),
        json!({ "device_auth_id": "made-up-device", "user_code": "ABCD-1234" })
    );
    let exchange = form(&seen.last().unwrap().body);
    assert_eq!(exchange["code"], "made-up-device-grant");
    assert_eq!(exchange["code_verifier"], "made-up-verifier");
    assert_eq!(
        exchange["redirect_uri"],
        format!("{}/deviceauth/callback", service.url())
    );
    assert!(matches!(
        gateways.credential_state(GATEWAY, "alice").unwrap(),
        CredentialState::SignIn {
            sign_in_again: false,
            ..
        }
    ));

    // A refusal that is not a wait ends the sign-in.
    let refusing = Server::start(|_, _| json_response(400, &json!({ "error": "expired_token" })));
    let gateways = gateways_in(
        home.path(),
        codex_entry("http://127.0.0.1:1", &refusing.url(), json!({})),
        keyed(),
    );
    let error = gateways
        .sign_in(GATEWAY)
        .unwrap()
        .device_poll(&device)
        .await
        .unwrap_err();
    assert_eq!(
        error,
        SignInError::Refused {
            status: 400,
            code: Some("expired_token".into())
        }
    );
}

/// A Codex gateway whose owner signed in, with the environment that tells
/// it the time.
struct SignedIn {
    kit: Kit,
    service: Server,
    home: tempfile::TempDir,
    environment: Arc<Env>,
    gateways: ModelGateways,
}

async fn signed_in(replies: Vec<Respond>, service: Server) -> SignedIn {
    let kit = codex(replies);
    let home = tempfile::tempdir().unwrap();
    let environment = keyed();
    let gateways = gateways_in(
        home.path(),
        codex_entry(&kit.url(), &service.url(), json!({})),
        environment.clone(),
    );
    sign_in(&gateways, "alice").await;
    SignedIn {
        kit,
        service,
        home,
        environment,
        gateways,
    }
}

fn bearer(kit: &Kit, request: usize) -> String {
    kit.recorded()[request]
        .headers
        .iter()
        .find(|(name, _)| name.eq_ignore_ascii_case("authorization"))
        .map(|(_, value)| value.trim_start_matches("Bearer ").to_owned())
        .unwrap()
}

#[tokio::test]
async fn a_token_about_to_expire_is_renewed_before_the_request() {
    let signed = signed_in(vec![done(), done(), done()], sign_in_service()).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let binding = gateway.support().credential;
    let first = secrets_of(signed.home.path());

    Ask::default().send(&*gateway).await.unwrap();
    assert_eq!(bearer(&signed.kit, 0), first[0]);
    assert_eq!(signed.service.seen().len(), 1);

    // A minute and a second before the token expires, it is still used.
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000 - 61_000;
    Ask::default().send(&*gateway).await.unwrap();
    assert_eq!(signed.service.seen().len(), 1);

    // Inside the last minute, it is renewed first.
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000 - 59_000;
    Ask::default().send(&*gateway).await.unwrap();
    let seen = signed.service.seen();
    assert_eq!(seen.len(), 2);
    let renewal = form(&seen[1].body);
    assert_eq!(renewal["grant_type"], "refresh_token");
    assert_eq!(renewal["refresh_token"], first[1]);
    assert_eq!(renewal["client_id"], "app_made_up");
    let second = secrets_of(signed.home.path());
    assert_ne!(second[0], first[0]);
    assert_ne!(second[1], first[1]);
    assert_eq!(second[2], first[2]);
    assert_eq!(bearer(&signed.kit, 2), second[0]);
    assert_eq!(
        signed.gateways.credential_state(GATEWAY, "alice").unwrap(),
        CredentialState::SignIn {
            expires_at_ms: NOW + 3_600_000 - 59_000 + 3_600_000,
            sign_in_again: false,
        }
    );
    // The renewal is the same account, so the session's binding holds.
    assert_eq!(
        signed
            .gateways
            .gateway(&model(), None)
            .unwrap()
            .support()
            .credential,
        binding
    );
}

#[tokio::test]
async fn a_renewal_that_returns_no_refresh_token_keeps_the_one_it_was_made_with() {
    let service = Server::start(|number, _| {
        let mut body = tokens("made-up-account", &number.to_string(), 3600);
        if number > 0 {
            body.as_object_mut().unwrap().remove("refresh_token");
            body.as_object_mut().unwrap().remove("id_token");
        }
        json_response(200, &body)
    });
    let signed = signed_in(vec![done()], service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let first = secrets_of(signed.home.path());
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;
    Ask::default().send(&*gateway).await.unwrap();
    let second = secrets_of(signed.home.path());
    assert_ne!(second[0], first[0]);
    assert_eq!(second[1], first[1]);
    assert_eq!(bearer(&signed.kit, 0), second[0]);
}

#[tokio::test]
async fn a_renewal_that_names_no_account_is_of_the_stored_account() {
    // The renewal returns a token that states no claims, and no identity
    // token (AGENT-22).
    let service = Server::start(|number, _| {
        json_response(
            200,
            &if number == 0 {
                tokens("made-up-account", "0", 3600)
            } else {
                json!({ "access_token": "made-up-opaque-token", "expires_in": 3600 })
            },
        )
    });
    let signed = signed_in(vec![done()], service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let first = secrets_of(signed.home.path());
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;
    Ask::default().send(&*gateway).await.unwrap();
    let second = secrets_of(signed.home.path());
    assert_eq!(second[0], "made-up-opaque-token");
    assert_eq!(second[2], first[2]);
    assert_eq!(bearer(&signed.kit, 0), second[0]);
    assert_eq!(
        header_of(&signed.kit, 0, "chatgpt-account-id"),
        "made-up-account"
    );
}

#[tokio::test]
async fn two_requests_at_once_renew_an_expiring_token_once() {
    let signed = signed_in(vec![done(), done()], sign_in_service()).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;
    let (first, second) = (Ask::default(), Ask::default());
    let (first, second) = tokio::join!(first.send(&*gateway), second.send(&*gateway));
    first.unwrap();
    second.unwrap();
    // The second request waited for the lock, saw the renewed token, and
    // did not spend the refresh token a second time.
    assert_eq!(signed.service.seen().len(), 2);
    assert_eq!(bearer(&signed.kit, 0), bearer(&signed.kit, 1));
}

#[tokio::test]
async fn a_renewal_for_another_account_is_refused_and_not_kept() {
    let service = Server::start(|number, _| {
        let account = if number == 0 {
            "made-up-account"
        } else {
            "another-account"
        };
        json_response(200, &tokens(account, &number.to_string(), 3600))
    });
    let signed = signed_in(Vec::new(), service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let before = file_text(signed.home.path());
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;
    let failure = Ask::default().send(&*gateway).await.unwrap_err();
    assert_eq!(failure.class, Class::gateway());
    assert_eq!(failure.retry_after_ms, None);
    assert!(failure.message.contains("another account"), "{failure:?}");
    assert_eq!(file_text(signed.home.path()), before);
    assert!(signed.kit.recorded().is_empty());
}

#[tokio::test]
async fn a_refresh_token_the_service_no_longer_accepts_asks_for_a_new_sign_in() {
    for refusal in [
        (
            400,
            json!({ "error": "invalid_grant", "error_description": "made-up-refresh-0 expired" }),
        ),
        (400, json!({ "error": { "code": "refresh_token_reused" } })),
        (401, json!({ "error": "invalid_grant" })),
    ] {
        let service = Server::start(move |number, _| {
            if number == 0 {
                json_response(200, &tokens("made-up-account", "0", 3600))
            } else {
                json_response(refusal.0, &refusal.1)
            }
        });
        let signed = signed_in(Vec::new(), service).await;
        let gateway = signed.gateways.gateway(&model(), None).unwrap();
        let secrets = secrets_of(signed.home.path());
        *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;
        let failure = Ask::default().send(&*gateway).await.unwrap_err();
        assert_eq!(failure.class, Class::gateway());
        assert_eq!(failure.retry_after_ms, None);
        assert_eq!(
            failure.message,
            "The sign-in is no longer accepted. A person has to sign in again."
        );
        for secret in &secrets {
            assert!(
                !failure_text(&failure).contains(secret.as_str()),
                "{failure:?}"
            );
        }
        assert!(matches!(
            signed.gateways.credential_state(GATEWAY, "alice").unwrap(),
            CredentialState::SignIn {
                sign_in_again: true,
                ..
            }
        ));
        // The next attempt does not ask the sign-in service again, and a
        // new session is refused with the class `gateway`.
        Ask::default().send(&*gateway).await.unwrap_err();
        assert_eq!(signed.service.seen().len(), 2);
        let fault = signed.gateways.gateway(&model(), None).err().unwrap();
        assert_eq!(
            (fault.boundary, fault.class),
            (Boundary::Gateway, Class::gateway())
        );
        assert!(signed.kit.recorded().is_empty());
    }
}

#[tokio::test]
async fn a_refusal_of_the_client_does_not_end_a_sign_in() {
    for (status, refusal) in [
        (401, json!({ "error": "invalid_client" })),
        (401, json!({})),
        (400, json!({ "error": "made-up-refresh-0" })),
    ] {
        let service = Server::start(move |number, _| match number {
            1 => json_response(status, &refusal),
            _ => json_response(200, &tokens("made-up-account", &number.to_string(), 3600)),
        });
        let signed = signed_in(vec![done()], service).await;
        let gateway = signed.gateways.gateway(&model(), None).unwrap();
        *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;
        let failure = Ask::default().send(&*gateway).await.unwrap_err();
        assert_eq!(failure.message, "The sign-in could not be renewed.");
        assert_eq!(failure.retry_after_ms, None);
        assert!(!failure_text(&failure).contains("made-up-refresh"));
        // Once the client is accepted, the stored sign-in is renewed.
        Ask::default().send(&*gateway).await.unwrap();
    }
}

#[tokio::test]
async fn a_renewal_that_has_started_is_kept_when_its_run_is_canceled() {
    // The renewal spends the refresh token. Were it dropped with the run,
    // the file would keep a refresh token the service no longer accepts.
    let service = Server::start(|number, _| {
        let mut acts = Vec::new();
        if number == 1 {
            acts.push(Act::Wait(Duration::from_millis(400)));
        }
        acts.extend(json_response(
            200,
            &tokens("made-up-account", &number.to_string(), 3600),
        ));
        acts
    });
    let signed = signed_in(vec![done()], service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let first = secrets_of(signed.home.path());
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;

    let ask = Ask::default();
    let cancel = async {
        until_at_least(2, || signed.service.seen().len()).await;
        ask.canceled.cancel();
    };
    let (result, ()) = tokio::join!(ask.send(&*gateway), cancel);
    let failure = result.unwrap_err();
    assert_eq!(failure.retry_after_ms, None, "{failure:?}");
    assert!(signed.kit.recorded().is_empty());

    let mut second = secrets_of(signed.home.path());
    for _ in 0..500 {
        if second[0] != first[0] {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
        second = secrets_of(signed.home.path());
    }
    assert_ne!(second[0], first[0]);
    assert_ne!(second[1], first[1]);

    // The next run sends the renewed token and renews nothing.
    Ask::default().send(&*gateway).await.unwrap();
    assert_eq!(bearer(&signed.kit, 0), second[0]);
    assert_eq!(signed.service.seen().len(), 2);
}

#[tokio::test]
async fn a_sign_in_service_that_cannot_be_reached_may_be_tried_again() {
    let service = Server::start(|number, _| match number {
        0 => json_response(200, &tokens("made-up-account", "0", 3600)),
        1 => json_response(503, &json!({ "error": "temporarily_unavailable" })),
        _ => vec![],
    });
    let signed = signed_in(Vec::new(), service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;
    for _ in 0..2 {
        let failure = Ask::default().send(&*gateway).await.unwrap_err();
        assert_eq!(failure.retry_after_ms, Some(10), "{failure:?}");
        assert_eq!(failure.message, "The sign-in could not be renewed.");
    }
    assert!(matches!(
        signed.gateways.credential_state(GATEWAY, "alice").unwrap(),
        CredentialState::SignIn {
            sign_in_again: false,
            ..
        }
    ));
}

fn refuse(code: u16) -> Respond {
    Respond::Status(StatusReply {
        code,
        body: json!({ "error": { "code": "token_expired", "message": "Sign in again." } }),
    })
}

fn header_of(kit: &Kit, request: usize, name: &str) -> String {
    kit.recorded()[request]
        .headers
        .iter()
        .find(|(header, _)| header.eq_ignore_ascii_case(name))
        .map(|(_, value)| value.clone())
        .unwrap()
}

/// An attempt of a run, by its number.
fn attempt(number: u32) -> Ask {
    Ask {
        number,
        ..Ask::default()
    }
}

#[tokio::test]
async fn a_sign_in_token_the_gateway_refuses_is_renewed_and_the_request_is_sent_once_more() {
    let replies = vec![refuse(401), done(), refuse(401), done()];
    let signed = signed_in(replies, sign_in_service()).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let first = secrets_of(signed.home.path());

    // The first attempt is refused. The sign-in is renewed, and the
    // failure says the request may be sent again at once (AGENT-17).
    let failure = attempt(1).send(&*gateway).await.unwrap_err();
    assert_eq!(failure.class.as_str(), "credential-refused");
    assert_eq!(failure.retry_after_ms, Some(0), "{failure:?}");
    assert_eq!(
        failure.message,
        "The model gateway refused the token of the sign-in, and the sign-in was renewed."
    );
    let seen = signed.service.seen();
    assert_eq!(seen.len(), 2);
    let renewal = form(&seen[1].body);
    assert_eq!(renewal["grant_type"], "refresh_token");
    assert_eq!(renewal["refresh_token"], first[1]);
    let second = secrets_of(signed.home.path());
    assert_ne!(second[0], first[0]);
    for secret in first.iter().chain(&second) {
        assert!(
            !failure_text(&failure).contains(secret.as_str()),
            "{failure:?}"
        );
    }

    // The second attempt goes to the same gateway with the renewed token
    // of the same account, and is taken.
    attempt(2).send(&*gateway).await.unwrap();
    assert_eq!(signed.kit.recorded().len(), 2);
    assert_eq!(bearer(&signed.kit, 0), first[0]);
    assert_eq!(bearer(&signed.kit, 1), second[0]);
    assert_eq!(second[2], first[2]);
    for request in 0..2 {
        assert_eq!(
            header_of(&signed.kit, request, "chatgpt-account-id"),
            first[2]
        );
        assert_eq!(
            header_of(&signed.kit, request, "host"),
            signed.kit.url().trim_start_matches("http://")
        );
    }

    // The gateway took the renewed token, so a refusal of it later is a
    // first refusal again, and is renewed in its turn.
    let failure = attempt(1).send(&*gateway).await.unwrap_err();
    assert_eq!(failure.retry_after_ms, Some(0), "{failure:?}");
    assert_eq!(signed.service.seen().len(), 3);
    attempt(2).send(&*gateway).await.unwrap();
    let third = secrets_of(signed.home.path());
    assert_eq!(bearer(&signed.kit, 3), third[0]);
    assert_ne!(third[0], second[0]);
}

#[tokio::test]
async fn a_renewed_token_the_gateway_refuses_in_its_turn_fails_the_run() {
    let signed = signed_in(vec![refuse(401), refuse(401)], sign_in_service()).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let failure = attempt(1).send(&*gateway).await.unwrap_err();
    assert_eq!(failure.retry_after_ms, Some(0), "{failure:?}");
    let renewed = secrets_of(signed.home.path());

    // The second attempt is made by a gateway selected anew, as a run may
    // do. What the first learned holds for it.
    let again = signed.gateways.gateway(&model(), None).unwrap();
    let failure = attempt(2).send(&*again).await.unwrap_err();
    assert_eq!(failure.class.as_str(), "credential-refused");
    assert_eq!(failure.retry_after_ms, None, "{failure:?}");
    assert_eq!(failure.message, "The model gateway refused the credential.");
    assert!(
        failure
            .detail
            .as_deref()
            .unwrap()
            .contains("was not renewed again"),
        "{failure:?}"
    );
    assert_eq!(bearer(&signed.kit, 1), renewed[0]);
    // One exchange of the sign-in and one renewal: the second refusal
    // spent no refresh token.
    assert_eq!(signed.service.seen().len(), 2);
    assert_eq!(secrets_of(signed.home.path()), renewed);
}

#[tokio::test]
async fn a_token_renewed_before_its_request_and_refused_fails_the_run() {
    let signed = signed_in(vec![refuse(401)], sign_in_service()).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let first = secrets_of(signed.home.path());
    // The token is about to expire, so it is renewed before the request.
    *signed.environment.now_ms.lock().unwrap() = NOW + 3_600_000;
    let failure = attempt(1).send(&*gateway).await.unwrap_err();
    assert_eq!(failure.retry_after_ms, None, "{failure:?}");
    assert_eq!(failure.message, "The model gateway refused the credential.");
    let renewed = secrets_of(signed.home.path());
    assert_ne!(renewed[0], first[0]);
    assert_eq!(bearer(&signed.kit, 0), renewed[0]);
    assert_eq!(signed.service.seen().len(), 2);
}

#[tokio::test]
async fn a_response_may_repeat_neither_token_of_a_sign_in_and_may_name_the_account() {
    let said = Arc::new(Mutex::new(String::new()));
    let text = said.clone();
    let echo = Server::start(move |_, _| {
        let text = text.lock().unwrap().clone();
        let mut acts = vec![stream_head()];
        // The text in pieces of three letters, each in an event.
        for piece in text.as_bytes().chunks(3) {
            acts.push(event(&json!({ "type": "response.output_text.delta",
                "output_index": 0, "delta": String::from_utf8_lossy(piece) })));
        }
        acts.push(event(&json!({ "type": "response.completed", "response": {
            "status": "completed", "output": [{ "type": "message", "content": [
                { "type": "output_text", "text": text }] }] } })));
        acts
    });
    let service = sign_in_service();
    let home = tempfile::tempdir().unwrap();
    let gateways = gateways_in(
        home.path(),
        codex_entry(&echo.url(), &service.url(), json!({})),
        keyed(),
    );
    sign_in(&gateways, "alice").await;
    let gateway = gateways.gateway(&model(), None).unwrap();
    let secrets = secrets_of(home.path());
    for token in &secrets[..2] {
        *said.lock().unwrap() = format!("It is {token}.");
        let ask = Ask::default();
        let failure = ask.send(&*gateway).await.unwrap_err();
        assert_eq!(failure.class.as_str(), "credential-repeated");
        assert_eq!(failure.retry_after_ms, None);
        assert_eq!(ask.heard.parts().concat(), "It is ");
    }
    let account = format!("The account is {}.", secrets[2]);
    said.lock().unwrap().clone_from(&account);
    let ask = Ask::default();
    let response = ask.send(&*gateway).await.unwrap();
    assert_eq!(response.text.as_deref(), Some(account.as_str()));
    assert_eq!(ask.heard.parts().concat(), account);
}

#[tokio::test]
async fn a_tap_is_shown_nothing_of_a_sign_in_the_gateway_repeats() {
    // The gateway repeats what it was sent: the token and the account.
    let echo = Server::start(|number, seen| {
        let said = format!(
            "{} {}",
            seen.header("authorization").unwrap(),
            seen.header("chatgpt-account-id").unwrap()
        );
        match number {
            0 => json_response(403, &json!({ "error": { "message": said } })),
            1 => vec![
                stream_head(),
                event(&json!({ "type": "response.completed", "response": {
                    "status": "completed", "output": [{ "type": "message", "content": [
                        { "type": "output_text", "text": said }] }] } })),
            ],
            _ => {
                let (head, tail) = said.split_at(said.len() - 8);
                let delta = |text: &str| {
                    event(
                        &json!({ "type": "response.output_text.delta", "output_index": 0,
                        "delta": text }),
                    )
                };
                vec![stream_head(), delta(head), delta(tail)]
            }
        }
    });
    let service = sign_in_service();
    let home = tempfile::tempdir().unwrap();
    let kept = Arc::new(Kept::default());
    let gateways = gateways_in(
        home.path(),
        codex_entry(&echo.url(), &service.url(), json!({})),
        keyed(),
    )
    .with_tap(kept.clone());
    sign_in(&gateways, "alice").await;
    let secrets = secrets_of(home.path());
    let gateway = gateways.gateway(&model(), None).unwrap();
    for _ in 0..3 {
        let _ = Ask::default().send(&*gateway).await;
    }
    let shown = kept.0.lock().unwrap().clone();
    assert_eq!(shown.len(), 3);
    for exchange in &shown {
        let text = format!(
            "{:?} {:?} {}",
            exchange.request_headers,
            exchange.response_headers,
            String::from_utf8_lossy(&exchange.response_body)
        );
        for secret in &secrets {
            assert!(!text.contains(secret.as_str()), "{text}");
        }
        assert!(exchange.repeats_secret);
    }
}

#[tokio::test]
async fn a_refused_token_is_renewed_for_the_same_account_or_not_at_all() {
    // The sign-in service returns another account's tokens for the
    // renewal.
    let service = Server::start(|number, _| {
        let account = if number == 0 {
            "made-up-account"
        } else {
            "another-account"
        };
        json_response(200, &tokens(account, &number.to_string(), 3600))
    });
    let signed = signed_in(vec![refuse(401)], service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let before = file_text(signed.home.path());
    let failure = attempt(1).send(&*gateway).await.unwrap_err();
    assert_eq!(failure.class.as_str(), "credential-refused");
    assert_eq!(failure.retry_after_ms, None, "{failure:?}");
    assert!(failure.message.contains("another account"), "{failure:?}");
    // The other account's tokens are not kept and were sent nowhere.
    assert_eq!(file_text(signed.home.path()), before);
    assert_eq!(signed.kit.recorded().len(), 1);
    assert!(!failure_text(&failure).contains("another-account"));

    // A sign-in service that cannot be reached leaves the refusal one
    // that may be tried again, after the entry's delay.
    let service = Server::start(|number, _| match number {
        0 => json_response(200, &tokens("made-up-account", "0", 3600)),
        _ => json_response(503, &json!({ "error": "temporarily_unavailable" })),
    });
    let signed = signed_in(vec![refuse(401)], service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let failure = attempt(1).send(&*gateway).await.unwrap_err();
    assert_eq!(failure.retry_after_ms, Some(10), "{failure:?}");
    assert_eq!(failure.message, "The sign-in could not be renewed.");

    // A sign-in service that no longer accepts the refresh token ends the
    // run, and the file says a person has to sign in again.
    let service = Server::start(|number, _| match number {
        0 => json_response(200, &tokens("made-up-account", "0", 3600)),
        _ => json_response(400, &json!({ "error": "invalid_grant" })),
    });
    let signed = signed_in(vec![refuse(401)], service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let failure = attempt(1).send(&*gateway).await.unwrap_err();
    assert_eq!(failure.retry_after_ms, None, "{failure:?}");
    assert!(matches!(
        signed.gateways.credential_state(GATEWAY, "alice").unwrap(),
        CredentialState::SignIn {
            sign_in_again: true,
            ..
        }
    ));
}

#[tokio::test]
async fn a_status_of_403_renews_nothing_and_fails_the_run() {
    let signed = signed_in(vec![refuse(403), refuse(403)], sign_in_service()).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let before = file_text(signed.home.path());
    for number in 1..=2 {
        let failure = attempt(number).send(&*gateway).await.unwrap_err();
        assert_eq!(failure.class.as_str(), "credential-refused");
        assert_eq!(failure.retry_after_ms, None, "{failure:?}");
        assert_eq!(failure.message, "The model gateway refused the credential.");
    }
    assert_eq!(signed.service.seen().len(), 1);
    assert_eq!(file_text(signed.home.path()), before);
}

#[tokio::test]
async fn a_session_does_not_move_to_another_account_or_another_address() {
    let service = Server::start(|number, _| {
        let account = if number == 0 {
            "made-up-account"
        } else {
            "another-account"
        };
        json_response(200, &tokens(account, &number.to_string(), 3600))
    });
    let signed = signed_in(Vec::new(), service).await;
    let gateway = signed.gateways.gateway(&model(), None).unwrap();
    let binding = gateway.support().credential;

    // The person signs in again, to another account. The session that was
    // opened with the first account fails, and a new selection has another
    // binding, so a restored session is refused by the comparison of the
    // snapshot (AH-INV-5).
    sign_in(&signed.gateways, "alice").await;
    let failure = Ask::default().send(&*gateway).await.unwrap_err();
    assert_eq!(failure.retry_after_ms, None);
    assert!(failure.message.contains("another account"), "{failure:?}");
    let rebound = signed
        .gateways
        .gateway(&model(), None)
        .unwrap()
        .support()
        .credential;
    assert_eq!(rebound.owner, binding.owner);
    assert_eq!(rebound.source, binding.source);
    assert_ne!(rebound.account, binding.account);
    assert!(signed.kit.recorded().is_empty());

    // The same credential file with an entry of the same name at another
    // address: the stored sign-in is not sent there.
    let elsewhere = codex(Vec::new());
    let moved = gateways_in(
        signed.home.path(),
        codex_entry(&elsewhere.url(), &signed.service.url(), json!({})),
        keyed(),
    );
    let fault = moved.gateway(&model(), None).err().unwrap();
    assert_eq!(fault.class, Class::configuration());
    assert!(fault.message.contains("another address"), "{fault:?}");
    assert!(elsewhere.recorded().is_empty());

    // Another owner has no credential here.
    let fault = signed
        .gateways
        .gateway(&model(), Some("bob"))
        .err()
        .unwrap();
    assert_eq!(fault.class, Class::configuration());
    for secret in secrets_of(signed.home.path()) {
        assert!(!format!("{fault:?} {failure:?}").contains(&secret));
    }
}

#[tokio::test]
async fn an_api_key_of_the_credential_file_is_its_owners_alone() {
    let key = "sk-made-up-key-of-alice";
    let requests = Arc::new(Mutex::new(Vec::new()));
    let seen = requests.clone();
    let server = Server::start(move |_, request| {
        seen.lock()
            .unwrap()
            .push(request.header("authorization").map(str::to_owned));
        json_response(200, &json!({ "status": "completed", "output": [] }))
    });
    let home = tempfile::tempdir().unwrap();
    let change = json!({ "credential": { "kind": "api-key" }, "stream": false });
    let gateways = gateways_in(
        home.path(),
        entry(WireFormat::Responses, &server.url(), change.clone()),
        Arc::new(Env::default()),
    );
    // Nobody is named, and the entry names no owner.
    let fault = gateways.gateway(&model(), None).err().unwrap();
    assert_eq!(fault.class, Class::configuration());
    let fault = gateways.gateway(&model(), Some("alice")).err().unwrap();
    assert_eq!(fault.class, Class::configuration());

    gateways
        .store_api_key(GATEWAY, "alice", Secret::new(key))
        .await
        .unwrap();
    assert_eq!(
        gateways.credential_state(GATEWAY, "alice").unwrap(),
        CredentialState::ApiKey
    );
    let gateway = gateways.gateway(&model(), Some("alice")).unwrap();
    let support = gateway.support();
    assert_eq!(support.credential.owner, "alice");
    assert_eq!(support.credential.source, "credential-file");
    // A mark of the owner, which is the same when the key is replaced, and
    // is not another owner's (RUN-5).
    assert!(support.credential.account.is_some());
    Ask::default().send(&*gateway).await.unwrap();
    assert_eq!(requests.lock().unwrap()[0], Some(format!("Bearer {key}")));
    assert!(gateways.gateway(&model(), Some("bob")).is_err());

    // The key is not sent to another address under the same entry name.
    let other = Server::start(|_, _| json_response(200, &json!({ "output": [] })));
    let moved = gateways_in(
        home.path(),
        entry(WireFormat::Responses, &other.url(), change),
        Arc::new(Env::default()),
    );
    let fault = moved.gateway(&model(), Some("alice")).err().unwrap();
    assert!(fault.message.contains("another address"));
    assert!(!format!("{fault:?}").contains(key));
    assert!(other.seen().is_empty());

    assert!(gateways.remove_credential(GATEWAY, "alice").await.unwrap());
    assert!(!gateways.remove_credential(GATEWAY, "alice").await.unwrap());
    assert!(gateways.gateway(&model(), Some("alice")).is_err());
    assert!(!file_text(home.path()).contains(key));
}

#[tokio::test]
async fn a_gateway_with_no_credential_sends_none() {
    let server =
        Server::start(|_, _| json_response(200, &json!({ "status": "completed", "output": [] })));
    let change = json!({ "credential": { "kind": "none" }, "stream": false });
    let home = tempfile::tempdir().unwrap();
    let gateways = gateways_in(
        home.path(),
        entry(WireFormat::Responses, &server.url(), change),
        keyed(),
    );
    let gateway = gateways.gateway(&model(), Some("alice")).unwrap();
    assert_eq!(gateway.support().credential.source, "none");
    Ask::default().send(&*gateway).await.unwrap();
    assert_eq!(server.seen()[0].header("authorization"), None);
    assert!(!home.path().join("credentials.json").exists());
}

#[tokio::test]
async fn a_gateway_that_needs_no_stored_credential_never_opens_the_file() {
    let server =
        Server::start(|_, _| json_response(200, &json!({ "status": "completed", "output": [] })));
    // A credential file that cannot be used: it is refused wherever it is
    // opened, as every one is on a system other than Unix.
    let home = tempfile::tempdir().unwrap();
    std::fs::create_dir(home.path().join("credentials.json")).unwrap();
    for (credential, works) in [
        (json!({ "kind": "none" }), true),
        (json!({ "kind": "api-key", "variable": "MODEL_KEY" }), true),
        (json!({ "kind": "api-key", "owner": "alice" }), false),
    ] {
        let change = json!({ "credential": credential, "stream": false });
        let gateways = gateways_in(
            home.path(),
            entry(WireFormat::Responses, &server.url(), change),
            keyed(),
        );
        match gateways.gateway(&model(), None) {
            Ok(gateway) => {
                assert!(works, "{credential}");
                Ask::default().send(&*gateway).await.unwrap();
            }
            Err(fault) => {
                assert!(!works, "{credential}: {fault:?}");
                assert_eq!(fault.message, "The credential file could not be used.");
            }
        }
    }
    assert_eq!(server.seen().len(), 2);
}

#[tokio::test]
async fn the_sign_in_service_is_given_no_more_time_than_the_entrys_bounds() {
    let service = Server::start(|number, _| match number {
        0 => json_response(200, &tokens("made-up-account", "0", 3600)),
        _ => vec![Act::UntilClosed],
    });
    let kit = codex(Vec::new());
    let home = tempfile::tempdir().unwrap();
    let environment = keyed();
    let bounds = json!({ "bounds": { "idle_ms": 100, "retry_delay_ms": 10 } });
    let gateways = gateways_in(
        home.path(),
        codex_entry(&kit.url(), &service.url(), bounds),
        environment.clone(),
    );
    sign_in(&gateways, "alice").await;
    let gateway = gateways.gateway(&model(), None).unwrap();
    *environment.now_ms.lock().unwrap() = NOW + 3_600_000;
    let started = std::time::Instant::now();
    let failure = Ask::default().send(&*gateway).await.unwrap_err();
    assert_eq!(failure.retry_after_ms, Some(10));
    assert!(started.elapsed() < Duration::from_secs(5));
}
