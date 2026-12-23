//! The vector file both ends of the browser protocol test against: each line
//! is a message as lowercase hex, a tab, and what it is. Run with
//! `BROWSER_VECTORS_WRITE=1` to write the file from the messages below.

#![cfg(not(target_arch = "wasm32"))]

use harness_browsing::message::*;
use std::{fs, path::PathBuf};

fn page() -> Page {
    Page {
        url: "https://shop.example/cart".into(),
        title: "Cart".into(),
        site: Some("https://shop.example".into()),
        sites: vec![
            Some("https://pay.example".into()),
            Some("https://shop.example".into()),
            None,
        ],
        away: false,
        tls: true,
    }
}

fn request(id: u64, session: Option<&str>, operation: Operation) -> ToHost {
    ToHost::Request(Request {
        id,
        session: session.map(str::to_owned),
        holds_account: false,
        audience: false,
        operation,
        keep: None,
    })
}

fn harness_messages() -> Vec<(&'static str, ToHost)> {
    let node = b"n1".to_vec();
    vec![
        (
            "hello from the harness, a reading run's scope",
            ToHost::Hello {
                features: vec!["sessions".into(), "scopes".into(), "audience".into()],
                scope: [7; 16],
                reading: true,
            },
        ),
        (
            "session-open of a locked-down session",
            request(
                1,
                Some("s1"),
                Operation::SessionOpen {
                    kind: Kind::LockedDown,
                    address: Address::Url("https://shop.example/".into()),
                },
            ),
        ),
        ("session-list", request(2, None, Operation::SessionList)),
        (
            "site-of two hosts",
            request(
                3,
                None,
                Operation::SiteOf(vec!["mail.example.co.uk".into(), "10.0.0.1".into()]),
            ),
        ),
        (
            "fill with a held value, holding account data, to a verified audience",
            ToHost::Request(Request {
                id: 4,
                session: Some("s1".into()),
                holds_account: true,
                audience: true,
                keep: Some(vec![1, 2, 3]),
                operation: Operation::Fill {
                    node: node.clone(),
                    value: Value::Held {
                        text: "ada@example.com".into(),
                        description: "the person's email address".into(),
                    },
                },
            }),
        ),
        (
            "type a card number",
            request(
                5,
                Some("s1"),
                Operation::Type {
                    node: node.clone(),
                    value: Value::Card("4111111111111111".into()),
                },
            ),
        ),
        (
            "press Enter on a node",
            request(
                6,
                Some("s1"),
                Operation::Press {
                    key: Key::Enter,
                    node: Some(node.clone()),
                },
            ),
        ),
        (
            "click a point",
            request(
                7,
                Some("r1"),
                Operation::Click(Target::Point { x: 10, y: 20 }),
            ),
        ),
        (
            "get text of a target",
            request(
                8,
                Some("r1"),
                Operation::Get {
                    get: Get::Text,
                    target: Some("main".into()),
                },
            ),
        ),
        (
            "wait for a load state",
            request(
                9,
                Some("s1"),
                Operation::Wait(Wait::LoadState(LoadState::Load)),
            ),
        ),
        (
            "sign in from the Weaver profile",
            request(10, Some("s1"), Operation::SignIn(From::OwnProfile)),
        ),
        (
            "hand off for a one-time code",
            request(11, Some("s1"), Operation::Handoff(Reason::OneTimeCode)),
        ),
        (
            "keep a label with the scope",
            request(12, None, Operation::Keep(vec![0, 1, 2])),
        ),
        ("withdraw", ToHost::Withdraw(4)),
        ("end the scope", ToHost::EndScope),
    ]
}

fn host_messages() -> Vec<(&'static str, ToHarness)> {
    let mut opened = Answer::of(1, Status::Ok);
    opened.page = Some(page());
    opened.opened = Some((Kind::LockedDown, Some("https://shop.example".into())));
    opened.account = Some(Account {
        input: false,
        sign_on: false,
        sites: vec![],
    });
    let mut listed = Answer::of(2, Status::Ok);
    listed.sessions = vec![Listed {
        name: "s1".into(),
        kind: Kind::LockedDown,
        site: Some("https://shop.example".into()),
        away: true,
        labels: vec![vec![9, 9], vec![9]],
    }];
    listed.labels = vec![vec![8]];
    let mut sites = Answer::of(3, Status::Ok);
    sites.sites = vec![Some("https://example.co.uk".into()), None];
    let mut screenshot = Answer::of(4, Status::Ok);
    screenshot.page = Some(page());
    screenshot.png = Some(b"\x89PNG\r\n\x1a\n".to_vec());
    let mut described = Answer::of(5, Status::Ok);
    described.element = Some(Element {
        role: "textbox".into(),
        tag: "input".into(),
        input_type: Some("text".into()),
        autocomplete: Some("cc-number".into()),
        name: "Card number".into(),
        submit: false,
        form_password: false,
        form_one_time_code: false,
        form_card: true,
    });
    let mut refused = Answer::of(6, Status::OffSite);
    refused.message = Some("not on the bound site".into());
    let mut signed = Answer::of(7, Status::Ok);
    signed.copied = Some(3);
    signed.handoff = Some(Handoff::Done);
    vec![
        (
            "hello from a host",
            ToHarness::Hello {
                features: vec!["sessions".into(), "display".into()],
            },
        ),
        ("a session-open result", ToHarness::Result(Box::new(opened))),
        ("a session-list result", ToHarness::Result(Box::new(listed))),
        ("a site-of result", ToHarness::Result(Box::new(sites))),
        ("a screenshot", ToHarness::Result(Box::new(screenshot))),
        ("a describe result", ToHarness::Result(Box::new(described))),
        ("an off-site refusal", ToHarness::Result(Box::new(refused))),
        (
            "a sign-in from the owner",
            ToHarness::Result(Box::new(signed)),
        ),
        ("the host ended the scope", ToHarness::Ended(Ended::Person)),
    ]
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("vectors.txt")
}

#[test]
fn every_message_round_trips_and_matches_the_vector_file() {
    let mut lines = Vec::new();
    for (what, message) in harness_messages() {
        let bytes = message.encode();
        assert_eq!(ToHost::decode(&bytes), Received::Known(message), "{what}");
        lines.push(format!("{}\tharness: {what}", hex(&bytes)));
    }
    for (what, message) in host_messages() {
        let bytes = message.encode();
        assert_eq!(
            ToHarness::decode(&bytes),
            Received::Known(message),
            "{what}"
        );
        lines.push(format!("{}\thost: {what}", hex(&bytes)));
    }
    let text = lines.join("\n") + "\n";
    if std::env::var_os("BROWSER_VECTORS_WRITE").is_some() {
        fs::write(file(), &text).unwrap();
    }
    assert_eq!(
        fs::read_to_string(file()).unwrap_or_default(),
        text,
        "`vectors.txt` is not what the messages encode to. If the change is meant, run \
         `BROWSER_VECTORS_WRITE=1 cargo test -p harness-browsing --test vectors` and commit it."
    );
}

#[test]
fn an_unknown_kind_is_skipped_and_an_unreadable_request_keeps_its_number() {
    assert_eq!(ToHost::decode(&[99, 1, 0, 0, 0, 0]), Received::Unknown);
    assert_eq!(ToHarness::decode(&[99]), Received::Unknown);
    let mut bytes = request(41, Some("s1"), Operation::Back).encode();
    // An extra known field of the operation: `back` takes no `url`.
    let ToHost::Request(r) = (match ToHost::decode(&bytes) {
        Received::Known(m) => m,
        other => panic!("{other:?}"),
    }) else {
        unreachable!()
    };
    let mut op = r.operation.record();
    op.text(2, "https://a.example");
    let mut f = harness_browsing::wire::Fields::new();
    f.u64(1, 41).text(2, "s1").record(4, &op);
    bytes = f.message(2);
    assert_eq!(ToHost::decode(&bytes), Received::Unreadable(Some(41)));
    let mut f = harness_browsing::wire::Fields::new();
    f.u64(1, 42)
        .text(2, "bad name")
        .record(4, &Operation::Back.record());
    assert_eq!(
        ToHost::decode(&f.message(2)),
        Received::Unreadable(Some(42))
    );
}

#[test]
fn a_page_that_breaks_the_page_rules_is_refused() {
    let decoded = |p: Page| {
        let mut answer = Answer::of(1, Status::Ok);
        answer.page = Some(p);
        ToHarness::decode(&ToHarness::Result(Box::new(answer)).encode())
    };
    let changed = |change: fn(&mut Page)| {
        let mut p = page();
        change(&mut p);
        p
    };
    for (what, p) in [
        ("sites out of order", changed(|p| p.sites.reverse())),
        ("an away page with an address", changed(|p| p.away = true)),
        (
            "a main frame's site missing from its sites",
            changed(|p| p.sites.retain(|s| s != &p.site)),
        ),
        (
            "a main frame with no site and no frame without one",
            changed(|p| {
                p.site = None;
                p.sites.retain(Option::is_some);
            }),
        ),
        (
            "TLS on a page not loaded over https",
            changed(|p| p.url = "http://shop.example/cart".into()),
        ),
    ] {
        assert_eq!(decoded(p), Received::Unreadable(None), "{what}");
    }
    let plain = changed(|p| {
        p.url = "http://shop.example/cart".into();
        p.tls = false;
    });
    assert!(matches!(decoded(plain), Received::Known(_)));
}
