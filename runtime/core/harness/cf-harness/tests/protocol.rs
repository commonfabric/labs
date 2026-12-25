//! The control protocol on a socket and on standard input and output
//! (RUN-3 to RUN-12, RUN-25, RUN-26).

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::{collections::BTreeSet, os::unix::fs::PermissionsExt};

use harness_kit::scenario::merge;
use harness_records::{SessionId, SessionStatus};
use serde_json::{Value, json};
use support::*;

#[test]
fn t_run_11_the_socket_and_each_secret_are_readable_by_their_owner_alone() {
    let world = World::new(vec![], json!({}));
    world.configure(&json!({ "connections": { "socket": { "one": {}, "two": {} } } }));
    let serving = world.listen();

    let mode =
        |path: &std::path::Path| std::fs::metadata(path).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&serving.socket), 0o600);
    assert_eq!(mode(&serving.secret_file("one")), 0o600);
    assert_eq!(mode(&serving.secret_file("two")), 0o600);
    assert_ne!(serving.secret("one"), serving.secret("two"));
    assert_eq!(serving.secret("one").len(), 64);

    // The files end with the process.
    let (socket, secret) = (serving.socket.clone(), serving.secret_file("one"));
    assert!(serving.terminate().success());
    assert!(!socket.exists() && !secret.exists());
}

#[test]
fn run_12_only_a_socket_that_a_harness_left_is_replaced() {
    use std::os::unix::net::UnixListener;
    let world = World::new(vec![], json!({}));
    let socket = world.place.home().join("serve.sock");
    let refused = || {
        let ran = world.output("serve", &[]);
        assert_eq!(ran.status.code(), Some(1));
        assert!(socket.exists());
    };
    // Another program's, which listens, and which has ended.
    let listener = UnixListener::bind(&socket).unwrap();
    refused();
    drop(listener);
    refused();
    std::fs::remove_file(&socket).unwrap();

    // One that a harness left when it was killed.
    let mut serving = world.listen();
    serving.child.kill().unwrap();
    serving.child.wait().unwrap();
    assert!(socket.exists());
    let serving = world.listen();
    assert!(serving.connect("default").open(None).is_ok());

    // One whose harness goes on, by the lock it holds, though nothing
    // answers at the path.
    std::fs::remove_file(&socket).unwrap();
    drop(UnixListener::bind(&socket).unwrap());
    let other = World::new(vec![], json!({}));
    let path = socket.to_str().unwrap();
    let ran = other.output("serve", &["--socket", path]);
    assert_eq!(ran.status.code(), Some(1));
    let said = String::from_utf8_lossy(&ran.stderr).into_owned();
    assert!(said.contains("Another process listens"), "{said}");
    assert!(socket.exists());
    drop(serving);
}

#[test]
fn t_run_11_a_connection_is_served_only_after_a_connect_that_presents_a_secret() {
    let world = World::new(vec![], json!({}));
    let serving = world.listen();

    // A first request that is another one is closed with no response.
    for line in [
        r#"{"id":"1","method":"describe","params":{}}"#,
        r#"{"id":"1","method":"session.list","params":{}}"#,
        r#"{"id":"1","method":"connect","params":[]}"#,
        "not JSON",
    ] {
        let mut client = serving.open();
        client.connection.send_line(line).unwrap();
        assert_eq!(client.connection.until(LIMIT, |_| None::<()>), None);
        assert_eq!(client.connection.received(), Vec::<Value>::new(), "{line}");
    }
    // A wrong secret, and none, are refused, and the connection is closed.
    for secret in [None, Some("0".repeat(64)), Some(String::new())] {
        let mut client = serving.open();
        let refused = client.connect(secret, &[]).unwrap_err();
        assert_eq!(refused.class.as_str(), "authority");
        assert_eq!(client.connection.until(LIMIT, |_| None::<()>), None);
        assert_eq!(client.connection.received().len(), 1);
    }
    let mut client = serving.connect("default");
    assert!(client.raw("2", "session.list", json!({}))["result"].is_object());
}

#[test]
fn t_run_11_a_later_connect_presents_the_secret_the_connection_was_admitted_with() {
    let world = World::new(vec![], json!({}));
    world.configure(&json!({ "connections": { "socket": { "one": {}, "two": {} } } }));
    let serving = world.listen();
    let mut client = serving.connect("one");
    assert!(client.connect(Some(serving.secret("two")), &[]).is_err());
    assert!(client.connect(Some(serving.secret("one")), &[]).is_ok());
}

/// Each entry of a socket gives the same command, and only one may.
#[test]
fn run_26_a_connection_gives_the_commands_its_entry_lists_and_no_other() {
    let order = || {
        [
            calls("place_order", json!({})),
            says("I have done what I could."),
        ]
    };
    let world = World::with_bakery([order(), order(), order()].concat());
    let bea = "did:key:z6MkBea";
    world.configure(&json!({
        "surfaces": { "kit": ["did:key:z6MkKitOwner", bea] },
        "connections": { "socket": {
            "without": {},
            "another": { "commands": { "kit": [bea] } },
            "with": { "commands": kit_commands() },
        } },
    }));
    let serving = world.listen();

    for (entry, accepted) in [("without", false), ("another", false), ("with", true)] {
        let mut client = serving.connect(entry);
        let session = client.open(None).unwrap().session;
        client.order(&session, "Order two loaves.").unwrap();
        let events = client.after_runs(&session, 1);

        let role = &events[1]["body"]["parts"][0]["role"];
        let outcome = events
            .iter()
            .find(|event| event["kind"] == "tool-call-outcome")
            .unwrap();
        let state = &outcome["body"]["record"]["outcome"]["disposition"]["state"];
        // The turn runs in each case.
        assert_eq!(events.last().unwrap()["kind"], "run-completed", "{entry}");
        let expected = if accepted {
            ("direct-command", "ok")
        } else {
            ("context", "refused")
        };
        assert_eq!(
            (role.as_str(), state.as_str()),
            (Some(expected.0), Some(expected.1)),
            "{entry}"
        );
    }
    assert_eq!(world.endpoint.as_ref().unwrap().effects("place_order"), 1);
}

#[test]
fn run_12_a_connection_sees_the_sessions_it_opened_and_those_whose_keys_it_presents() {
    let world = World::new(vec![], json!({}));
    let serving = world.listen();
    let mut first = serving.connect("default");
    let keyed = first.open(Some("job-1")).unwrap().session;
    let other = first.open(None).unwrap().session;

    let mut second = serving.connect("default");
    let sessions = |client: &mut Client| -> BTreeSet<String> {
        client.raw("list", "session.list", json!({}))["result"]["sessions"]
            .as_array()
            .unwrap()
            .iter()
            .map(|session| session["session"].as_str().unwrap().to_owned())
            .collect()
    };
    assert_eq!(sessions(&mut first).len(), 2);
    assert!(sessions(&mut second).is_empty());
    // A session the connection may not see is refused as one that does not
    // exist is, by every method that names one.
    for session in [&keyed, &"ses-none".into(), &"../store".into()] {
        for (method, extra) in [
            ("session.get", json!({})),
            ("session.close", json!({})),
            ("turn.start", json!({ "parts": [] })),
            ("turn.message", json!({ "parts": [] })),
            ("turn.cancel", json!({})),
            ("events.read", json!({ "from": 0 })),
            ("events.follow", json!({ "from": 0 })),
            ("export", json!({ "directory": "/tmp/none" })),
        ] {
            let mut params = extra;
            params["session"] = json!(session);
            let refused = second.raw(&format!("{method}-{session}"), method, params);
            assert_eq!(refused["error"]["class"], "not-found", "{method}");
            assert_eq!(
                refused["error"]["message"],
                "The connection sees no session of that identifier."
            );
        }
    }

    let presented = second
        .connect(Some(serving.secret("default")), &["job-1", "job-2"])
        .unwrap();
    assert_eq!(presented.sessions.len(), 1);
    assert_eq!(presented.sessions[0].session, keyed);
    assert!(second.get(&keyed).is_ok());
    assert!(second.get(&other).is_err());
}

#[test]
fn t_run_4_one_key_opens_one_session_and_starts_one_turn_also_after_a_restart() {
    let world = World::new(vec![says("Hello.")], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(Some("job-1")).unwrap().session;
    assert_eq!(client.open(Some("job-1")).unwrap().session, session);
    assert_ne!(client.open(Some("job-2")).unwrap().session, session);
    let part = json!({ "role": "context", "text": "Say hello." });
    let first = client
        .start(&session, part.clone(), Some("turn-1"))
        .unwrap();
    client.after_runs(&session, 1);
    assert_eq!(
        client
            .start(&session, part.clone(), Some("turn-1"))
            .unwrap(),
        first
    );
    serving.kill();

    let mut serving = world.serve();
    let client = &mut serving.client;
    assert_eq!(client.open(Some("job-1")).unwrap().session, session);
    assert_eq!(client.start(&session, part, Some("turn-1")).unwrap(), first);
    assert_eq!(
        client.after_runs(&session, 1).len() as u64,
        client.get(&session).unwrap().next_position
    );
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn t_run_3_a_caller_that_reconnects_receives_each_later_event_once_also_after_a_restart() {
    // Each turn stores five events: its start, the attempt, its usage, the
    // message, and the end of the run.
    const TURNS: usize = 101;
    let world = World::new((0..=TURNS).map(|_| says("Hello.")).collect(), json!({}));
    let serving = world.listen();
    let mut first = serving.connect("default");
    let session = first.open(Some("job-1")).unwrap().session;
    first.say(&session, "Say hello.").unwrap();
    let held = first.after_runs(&session, 1);
    let position = held.last().unwrap()["position"].as_u64().unwrap();
    drop(first);

    let mut second = serving.connect("default");
    second
        .connect(Some(serving.secret("default")), &["job-1"])
        .unwrap();
    let follow = second.follow(&session, position + 1);
    for turn in 1..=TURNS {
        second.say(&session, "Again.").unwrap();
        second.events(&follow, |events| {
            events.iter().filter(|event| is_end(event)).count() >= turn
        });
    }
    let end = second.get(&session).unwrap().next_position;
    assert!(end - position > 500, "{end}");

    let wanted: Vec<u64> = (position + 1..end).collect();
    let reads = |client: &mut Client| {
        let follow = client.follow(&session, position + 1);
        let events = client.events(&follow, |events| events.len() >= wanted.len());
        assert_eq!(positions(&events), wanted);
        events
    };
    let before = reads(&mut second);
    assert!(serving.terminate().success());

    let serving = world.listen();
    let mut third = serving.connect("default");
    third
        .connect(Some(serving.secret("default")), &["job-1"])
        .unwrap();
    assert_eq!(reads(&mut third), before);
}

#[test]
fn t_run_3_two_follows_are_apart_and_a_stopped_one_sends_nothing_more() {
    let world = World::new(vec![says("One."), says("Two."), says("Three.")], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let one = client.open(None).unwrap().session;
    let two = client.open(None).unwrap().session;
    let (of_one, of_two) = (client.follow(&one, 0), client.follow(&two, 0));
    client.say(&one, "Say one.").unwrap();
    client.events(&of_one, |events| events.iter().any(is_end));
    client.say(&two, "Say two.").unwrap();
    let events = client.events(&of_two, |events| events.iter().any(is_end));
    assert!(events.iter().all(|event| event["session"] == two.as_str()));
    assert!(
        client
            .events(&of_one, |_| true)
            .iter()
            .all(|event| event["session"] == one.as_str())
    );

    let stopped = client.raw("stop", "events.stop", json!({ "follow": of_one }));
    let sent = client.events(&of_one, |_| true).len() as u64;
    assert_eq!(stopped["result"]["next"], sent);
    client.say(&one, "Say three.").unwrap();
    let later = client.follow(&one, sent);
    client.events(&later, |events| events.iter().any(is_end));
    assert_eq!(client.events(&of_one, |_| true).len() as u64, sent);
    let again = client.raw("again", "events.stop", json!({ "follow": of_one }));
    assert_eq!(again["error"]["class"], "not-found");
}

#[test]
fn agent_25_the_parts_of_a_response_are_notices_to_a_follow_of_that_moment() {
    let world = World::new(vec![says("A long hello.")], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    let follow = client.follow(&session, 0);
    client.say(&session, "Say hello.").unwrap();
    client.events(&follow, |events| events.iter().any(is_end));
    let received = client.connection.received();
    let place = |found: &dyn Fn(&Value) -> bool| received.iter().position(found).unwrap();
    let part = place(&|message| {
        message["follow"] == follow.as_str() && message["notice"]["kind"] == "model-part"
    });
    let message = place(&|message| message["event"]["kind"] == "model-message");
    assert!(part < message);
    // A follow that starts later is sent the stored events alone.
    let later = client.follow(&session, 0);
    client.events(&later, |events| events.iter().any(is_end));
    let notices = client
        .connection
        .received()
        .iter()
        .filter(|message| message["follow"] == later.as_str() && message.get("notice").is_some())
        .count();
    assert_eq!(notices, 0);
}

#[test]
fn run_10_a_follow_with_a_ceiling_is_sent_no_content_above_it() {
    let ada = json!({ "confidentiality": [[{ "user": "did:key:z6MkAda" }]], "integrity": [] });
    let world = World::new(
        vec![says("The loaf is for Ada.")],
        json!({ "ceiling": ada }),
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    let follow = client.raw(
        "low",
        "events.follow",
        json!({ "session": session, "from": 0,
                "ceiling": { "confidentiality": [], "integrity": [] } }),
    );
    assert!(follow["result"].is_object());
    let part = json!({ "role": "context", "text": "A loaf for Ada.", "label": ada });
    client.start(&session, part, None).unwrap();
    let events = client.events("low", |events| events.iter().any(is_end));
    assert_eq!(
        positions(&events),
        (0..events.len() as u64).collect::<Vec<_>>()
    );
    assert!(events[1]["withheld"] == true && events[1].get("body").is_none());
    let sent: String = client
        .connection
        .received()
        .iter()
        .filter(|message| message["follow"] == "low")
        .map(Value::to_string)
        .collect();
    assert!(!sent.contains("Ada") && !sent.contains("notice"), "{sent}");
}

#[test]
fn t_run_7_the_callers_record_is_kept_byte_for_byte_and_has_no_effect() {
    let world = World::new(vec![says("Hello.")], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let open = |id: &str, caller: &str| {
        format!(
            r#"{{"id":"{id}","method":"session.open","params":{{"profile":{{"name":"main"}},"caller":{caller}}}}}"#
        )
    };
    // The spacing, the order of the members, and the form of the number are
    // the caller's, and one member has the name of a field of the protocol.
    let record = r#"{ "z":1.50, "credential_owner" : "somebody","a":[ ] }"#;
    client.connection.send_line(&open("open", record)).unwrap();
    let opened = client.connection.response(&"open".into()).unwrap().unwrap();
    let session: SessionId = opened["session"]["session"].as_str().unwrap().into();
    let directory = world.export_directory("caller");
    let export = client.export(&session, &directory);
    let snapshot = String::from_utf8(export["snapshot.json"].clone()).unwrap();
    assert!(snapshot.contains(record), "{snapshot}");
    let read: Value = serde_json::from_str(&snapshot).unwrap();
    assert_eq!(read["credential"]["owner"], "kit");

    let large = format!(r#"{{"a":"{}"}}"#, "x".repeat(16 * 1024));
    client.connection.send_line(&open("large", &large)).unwrap();
    let refused = client.connection.response(&"large".into()).unwrap();
    assert_eq!(refused.unwrap_err().class.as_str(), "invalid");
}

#[test]
fn t_run_2_a_turn_during_a_run_is_refused_and_a_close_cancels_the_run() {
    let world = World::new(vec![held(says("Never sent."))], json!({}));
    let mut serving = world.serve();
    let group = serving.child.id();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    let part = json!({ "role": "context", "text": "Say hello." });
    let first = client
        .start(&session, part.clone(), Some("turn-1"))
        .unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    assert_eq!(client.start(&session, part, Some("turn-1")).unwrap(), first);
    let refused = client.say(&session, "Say it twice.").unwrap_err();
    assert_eq!(refused.class.as_str(), "busy");

    let closed = client.raw("close", "session.close", json!({ "session": session }));
    assert_eq!(closed["result"]["session"]["status"], "closed");
    assert_eq!(
        closed["result"]["session"]["run"]["status"]["status"],
        "cancelled"
    );
    let follow = client.follow(&session, 0);
    let events = client.events(&follow, |events| {
        events
            .last()
            .is_some_and(|event| event["kind"] == "session-closed")
    });
    assert_eq!(events.iter().filter(|event| is_end(event)).count(), 1);
    assert_eq!(
        client.say(&session, "More.").unwrap_err().class.as_str(),
        "closed"
    );
    assert!(serving.end().success());
    assert_eq!(harness_kit::binary::processes_of(group).unwrap(), 0);
}

#[test]
fn run_6_a_message_that_is_no_request_of_the_protocol_is_refused_and_the_connection_goes_on() {
    let world = World::new(vec![], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let unknown = client.raw("1", "session.rename", json!({}));
    assert_eq!(unknown["error"]["class"], "unsupported");
    let wrong = client.raw("2", "session.get", json!({ "session": 4 }));
    assert_eq!(wrong["error"]["class"], "invalid");
    client.connection.send_line("{\"id\":").unwrap();
    client.connection.send_line("").unwrap();
    let extra = client.raw("3", "session.list", json!({ "later": true }));
    assert!(extra["result"].is_object());
    let refused = client
        .connection
        .until(LIMIT, |received| {
            received.iter().find(|message| message["id"] == "").cloned()
        })
        .unwrap();
    assert_eq!(refused["error"]["class"], "invalid");
    let far = client.open(None).unwrap().session;
    let past = client.raw(
        "4",
        "events.read",
        json!({ "session": far, "from": 1_u64 << 33 }),
    );
    assert_eq!(past["error"]["class"], "invalid");
    let none = client.raw("5", "events.read", json!({ "session": far, "from": 7 }));
    assert_eq!(none["result"], json!({ "events": [], "next": 7 }));
}

#[test]
fn a_caller_that_reads_nothing_slows_no_other_connection() {
    use std::io::Write;
    let world = World::new(vec![says(&"x".repeat(40_000))], json!({}));
    let serving = world.listen();
    let mut client = serving.connect("default");
    let session = client.open(Some("job")).unwrap().session;
    client.say(&session, "Say a lot.").unwrap();
    client.after_runs(&session, 1);

    // A connection asks for the log five hundred times and reads none of it.
    let mut silent = std::os::unix::net::UnixStream::connect(&serving.socket).unwrap();
    let connect = json!({ "id": "c", "method": "connect",
        "params": { "secret": serving.secret("default"), "keys": ["job"] } });
    writeln!(silent, "{connect}").unwrap();
    silent
        .set_write_timeout(Some(std::time::Duration::from_secs(1)))
        .unwrap();
    for index in 0..500 {
        let read = json!({ "id": format!("r{index}"), "method": "events.read",
                           "params": { "session": session, "from": 0 } });
        if writeln!(silent, "{read}").is_err() {
            break;
        }
    }
    let state = client.get(&session).unwrap();
    assert_eq!(state.status, SessionStatus::Open);
    let resident = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &serving.child.id().to_string()])
        .output()
        .unwrap();
    let kib: u64 = String::from_utf8_lossy(&resident.stdout)
        .trim()
        .parse()
        .unwrap();
    assert!(kib < 200 * 1024, "{kib} KiB");
    drop(silent);
    assert!(client.get(&session).is_ok());
}

#[test]
fn run_7_a_connection_has_a_bounded_number_of_follows() {
    let world = World::new(vec![], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    let follow = json!({ "session": session, "from": 0 });
    for index in 0..64 {
        let started = client.raw(&format!("f{index}"), "events.follow", follow.clone());
        assert!(started["result"].is_object());
    }
    let refused = client.raw("f64", "events.follow", follow.clone());
    assert_eq!(refused["error"]["class"], "limit");
    client.raw("stop", "events.stop", json!({ "follow": "f0" }));
    assert!(client.raw("f65", "events.follow", follow.clone())["result"].is_object());
}

#[test]
fn run_13_a_connection_sends_a_profile_and_exports_only_where_its_entry_says_so() {
    let world = World::new(vec![], json!({}));
    let exports = world.export_directory("");
    world.configure(&json!({ "connections": { "socket": {
        "plain": {}, "full": { "inline_profiles": true, "export_roots": [exports] } } } }));
    let serving = world.listen();
    let profile = serde_json::to_value(&world.profile).unwrap();
    let open = json!({ "profile": { "inline": profile } });
    let mut plain = serving.connect("plain");
    let refused = plain.raw("1", "session.open", open.clone());
    assert_eq!(refused["error"]["class"], "authority");
    assert_eq!(refused["error"]["field"], "profile");
    let own = plain.open(None).unwrap().session;
    let directory = world.export_directory("one");
    let export = json!({ "session": own, "directory": directory });
    assert_eq!(
        plain.raw("2", "export", export)["error"]["class"],
        "authority"
    );
    assert!(!directory.exists());

    let mut full = serving.connect("full");
    let opened = full.raw("1", "session.open", open);
    let session: SessionId = opened["result"]["session"]["session"]
        .as_str()
        .unwrap()
        .into();
    assert!(
        full.export(&session, &directory)
            .contains_key("events.jsonl")
    );
    // A directory that holds something is not written to again.
    let export = json!({ "session": session, "directory": directory });
    assert!(full.raw("2", "export", export)["error"].is_object());
}

#[test]
fn t_run_14_a_profile_outside_its_schema_is_refused_with_its_field_before_any_request() {
    let world = World::new(vec![], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let mut profile = serde_json::to_value(&world.profile).unwrap();
    profile["celing"] = json!({});
    let refused = client.raw(
        "1",
        "session.open",
        json!({ "profile": { "inline": profile } }),
    );
    assert_eq!(refused["error"]["class"], "invalid");
    assert_eq!(refused["error"]["field"], "celing");
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn tool_1_an_idle_session_is_dropped_and_its_providers_are_opened_again_on_use() {
    let mut world = World::with_bakery(vec![says("One."), says("Two.")]);
    world.profile.idle_ms = Some(1);
    world.write_profiles();
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    client.say(&session, "Say one.").unwrap();
    client.after_runs(&session, 1);
    let endpoint = world.endpoint.as_ref().unwrap();
    let listed = || {
        endpoint
            .received()
            .iter()
            .filter(|request| request.target == "/tools")
            .count()
    };
    let before = listed();
    std::thread::sleep(std::time::Duration::from_millis(200));
    client.say(&session, "Say two.").unwrap();
    client.after_runs(&session, 2);
    assert!(listed() > before);
    let second = &world.gateway.recorded()[1];
    assert!(String::from_utf8_lossy(&second.body).contains("Say one."));
}

#[test]
fn run_25_a_run_in_flight_fails_as_interrupted_where_the_configuration_says_so() {
    let world = World::new(vec![held(says("Never sent."))], json!({}));
    world.configure(&json!({ "interrupted_runs": "fail" }));
    let mut serving = world.serve();
    let session = serving.client.open(Some("job")).unwrap().session;
    serving.client.say(&session, "Say hello.").unwrap();
    assert!(world.gateway.wait_for_requests(1, LIMIT));
    serving.kill();

    let mut serving = world.serve();
    serving.client.connect(None, &["job"]).unwrap();
    let events = serving.client.after_runs(&session, 1);
    let failure = &events.last().unwrap()["body"]["report"]["outcome"]["failure"];
    assert_eq!(failure["class"], "interrupted");
    assert_eq!(world.gateway.recorded().len(), 1);
}

#[test]
fn t_agent_14_two_sessions_of_one_process_each_send_their_own_attribution() {
    let world = World::new((0..4).map(|_| says("Hello.")).collect(), json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let mut open = |id: &str, attribution: Value| {
        client.raw(
            id,
            "session.open",
            json!({ "profile": { "name": "main" }, "attribution": attribution }),
        )
    };
    let long = open("long", json!({ "invoker": "x".repeat(49) }));
    assert_eq!(long["error"]["class"], "invalid");
    let sessions: Vec<SessionId> = [("one", "desktop"), ("two", "console")]
        .iter()
        .map(|(id, invoker)| {
            open(id, json!({ "invoker": invoker }))["result"]["session"]["session"]
                .as_str()
                .unwrap()
                .into()
        })
        .collect();
    for turn in 0..2 {
        for session in &sessions {
            client.say(session, "Say hello.").unwrap();
            client.after_runs(session, turn + 1);
        }
    }
    let sent: Vec<Vec<String>> = world
        .gateway
        .recorded()
        .iter()
        .map(|request| {
            let mut values: Vec<String> = request
                .headers
                .iter()
                .filter(|(name, _)| name.to_ascii_lowercase().contains("harness"))
                .map(|(_, value)| value.clone())
                .collect();
            values.sort();
            values
        })
        .collect();
    let expected = |invoker: &str, session: &SessionId| {
        let mut values = vec![invoker.to_owned(), session.to_string()];
        values.sort();
        values
    };
    for (place, values) in sent.iter().enumerate() {
        let (invoker, session) = [("desktop", &sessions[0]), ("console", &sessions[1])][place % 2];
        assert_eq!(*values, expected(invoker, session));
    }
    // The snapshot says who supplied each field.
    let directory = world.export_directory("one");
    let export = client.export(&sessions[0], &directory);
    let snapshot: Value = serde_json::from_slice(&export["snapshot.json"]).unwrap();
    assert_eq!(snapshot["attribution"]["invoker"]["source"], "caller");
    assert_eq!(snapshot["attribution"]["session"]["source"], "harness");
}

#[test]
fn run_26_a_connections_default_label_is_joined_with_what_its_caller_states() {
    let ada = json!({ "confidentiality": [[{ "user": "did:key:z6MkAda" }]], "integrity": [] });
    let public = json!({ "confidentiality": [], "integrity": [] });
    let world = World::new(vec![says("Hello.")], json!({}));
    world.configure(&json!({ "connections": { "socket": {
        "plain": {}, "labeled": { "default_label": ada } } } }));
    let serving = world.listen();
    let part = json!({ "role": "context", "text": "Say hello.", "label": public });
    // The session's ceiling is public, so a part that takes the entry's
    // default label is above it, whatever its sender states.
    for (entry, accepted) in [("labeled", false), ("plain", true)] {
        let mut client = serving.connect(entry);
        let session = client.open(None).unwrap().session;
        let started = client.start(&session, part.clone(), None);
        match accepted {
            true => {
                started.unwrap();
                client.after_runs(&session, 1);
            }
            false => assert_eq!(started.unwrap_err().class.as_str(), "ceiling"),
        }
    }
    assert_eq!(world.gateway.recorded().len(), 1);
}

/// Makes the gateway `kit` take its key from the credential file, with
/// `owner` as the owner its entry names.
fn stored_keys(world: &World, owner: Option<&str>) {
    world.configure(&json!({ "gateways": { "kit": { "credential": null } } }));
    world.configure(&json!({ "gateways": { "kit": { "credential":
        { "kind": "api-key", "owner": owner } } } }));
    for owner in ["ada", "bea"] {
        store_key(world, owner, &format!("the-kits-key-of-{owner}"));
    }
}

#[test]
fn run_26_a_session_uses_the_stored_credential_of_an_owner_its_entry_lists_alone() {
    let open = |client: &mut Client, id: &str, params: Value| {
        let mut sent = json!({ "profile": { "name": "main" } });
        merge(&mut sent, &params);
        client.raw(id, "session.open", sent)
    };
    let entries = json!({ "connections": { "socket": {
        "none": {}, "ada": { "credential_owners": ["ada"] } } } });
    // The gateway's entry names `ada`, or nobody.
    for configured in [Some("ada"), None] {
        let world = World::new(vec![], json!({}));
        stored_keys(&world, configured);
        world.configure(&entries);
        let serving = world.listen();
        let mut none = serving.connect("none");
        let mut ada = serving.connect("ada");
        for (entry, owner) in [
            ("none", json!({ "credential_owner": "ada" })),
            ("none", json!({ "credential_owner": "bea" })),
            ("ada", json!({ "credential_owner": "bea" })),
        ] {
            let client = if entry == "ada" { &mut ada } else { &mut none };
            let refused = open(client, &format!("{owner}"), owner);
            assert_eq!(refused["error"]["class"], "configuration", "{refused}");
            assert_eq!(refused["error"]["field"], "credential_owner");
        }
        let opened = open(&mut ada, "ada", json!({ "credential_owner": "ada" }));
        assert!(opened.get("error").is_none(), "{opened}");
        // A session that names no owner is given nobody's credential
        // unless its entry lists whose it would be.
        let refused = open(&mut none, "nobody", json!({}));
        assert!(refused.get("error").is_some(), "{refused}");
        if configured.is_some() {
            assert_eq!(refused["error"]["field"], "credential_owner");
        }
        assert_eq!(
            open(&mut ada, "default", json!({})).get("error").is_none(),
            configured.is_some()
        );
        assert_eq!(world.gateway.recorded().len(), 0);
    }

    // The process that starts the harness is trusted.
    let world = World::new(vec![], json!({}));
    stored_keys(&world, None);
    let mut serving = world.serve();
    for owner in ["ada", "bea"] {
        let opened = open(
            &mut serving.client,
            owner,
            json!({ "credential_owner": owner }),
        );
        assert!(opened.get("error").is_none(), "{opened}");
    }
}

#[test]
fn run_26_a_child_reaches_no_stored_credential_its_connection_may_not_use() {
    // The session's own gateway has a key from a variable, whose owner is
    // `ada`, and the child's gateway the key that `ada` stored.
    let mut world = World::new(vec![], json!({}));
    world.configure(&json!({
        "gateways": { "kit": { "credential": { "owner": "ada" } } },
        "connections": { "socket": { "none": {}, "ada": { "credential_owners": ["ada"] } } },
    }));
    let path = world.place.home().join("configuration.json");
    let held: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    let mut other = held["gateways"]["kit"].clone();
    other["credential"] = json!({ "kind": "api-key" });
    world.configure(&json!({ "gateways": { "other": other } }));
    store_key_at(&world, "other", "ada", "the-kits-key-of-ada");
    let mut helper = world.profile.clone();
    helper.model.gateway = "other".into();
    world.profile.child_profiles = vec!["helper".into()];
    world.write_named(&[("main", &world.profile), ("helper", &helper)]);

    let serving = world.listen();
    for (entry, accepted) in [("none", false), ("ada", true)] {
        let opened = serving.connect(entry).open(None);
        assert_eq!(opened.is_ok(), accepted, "{entry}: {opened:?}");
        if let Err(refused) = opened {
            assert_eq!(refused.field.as_deref(), Some("credential_owner"));
        }
    }
}

#[test]
fn run_12_a_connection_sees_the_children_of_its_sessions_and_drives_none() {
    let delegate = calls(
        "delegate",
        json!({ "goal": "Say hello.", "profile": "helper" }),
    );
    let mut world = World::new(vec![delegate, says("Hello."), says("It did.")], json!({}));
    let helper = world.profile.clone();
    world.profile.loop_tools = vec![harness_records::LoopTool::Delegate];
    world.profile.child_profiles = vec!["helper".into()];
    world.write_named(&[("main", &world.profile), ("helper", &helper)]);
    let serving = world.listen();
    let mut client = serving.connect("default");
    let session = client.open(None).unwrap().session;
    client.say(&session, "Ask the helper.").unwrap();
    let events = client.after_runs(&session, 1);
    let child: SessionId = events
        .iter()
        .find(|event| event["kind"] == "child-started")
        .unwrap()["body"]["child"]["session"]
        .as_str()
        .unwrap()
        .into();

    assert_eq!(client.get(&child).unwrap().parent.unwrap().session, session);
    let listed = client.raw("list", "session.list", json!({}));
    assert_eq!(listed["result"]["sessions"].as_array().unwrap().len(), 2);
    let follow = client.follow(&child, 0);
    let seen = client.events(&follow, |events| events.iter().any(is_end));
    assert_eq!(seen[0]["kind"], "session-opened");
    for (method, params) in [
        ("turn.start", json!({ "parts": [] })),
        ("turn.message", json!({ "parts": [] })),
        ("turn.cancel", json!({})),
        ("session.close", json!({})),
    ] {
        let mut params = params;
        params["session"] = json!(child);
        let refused = client.raw(method, method, params);
        assert_eq!(refused["error"]["class"], "authority", "{method}");
    }
    // Another connection sees neither.
    let mut other = serving.connect("default");
    assert!(other.get(&child).is_err());
}

/// The snapshots of both sessions cannot be decoded.
#[test]
fn a_listing_decodes_no_snapshot() {
    let world = World::new(vec![], json!({}));
    let serving = world.listen();
    let mut client = serving.connect("default");
    let own = client.open(Some("job-1")).unwrap().session;
    let other = client.open(None).unwrap().session;
    assert!(serving.terminate().success());
    let db = rusqlite::Connection::open(world.store()).unwrap();
    for (session, snapshot) in [(&own, r#"{"profile_name":"main"}"#), (&other, "cut")] {
        let update = "UPDATE session SET snapshot = ?2 WHERE id = ?1";
        let changed = db.execute(update, (session.as_str(), snapshot.as_bytes()));
        assert_eq!(changed.unwrap(), 1);
    }
    drop(db);

    let serving = world.listen();
    let mut client = serving.connect("default");
    let secret = serving.secret("default");
    client.connect(Some(secret), &["job-1"]).unwrap();
    let listed = client.raw("list", "session.list", json!({}));
    let listed = listed["result"]["sessions"].as_array().unwrap();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0]["session"], json!(own));
    assert_eq!(listed[0]["profile"], "main");
}

/// A caller below the conversation sees the same wire frames after
/// replacing just the envelope's generated identifiers and timestamp.
fn low_frames(secret: &str) -> Vec<Vec<u8>> {
    let label = json!({"confidentiality":[[{"user":"did:key:z6MkReader"}]],"integrity":[]});
    // The input of the call holds what the model read, and its outcome is
    // public.
    let steps = vec![
        calls("list_flavors", json!({"note":secret})),
        says("Received."),
    ];
    let mut world = World::with_changed_bakery(steps, json!({"ceiling":label}));
    world.profile.providers[0].destination = Some(harness_records::Destination::ToolEndpoint {});
    world.write_profiles();
    world.configure(&json!({
        "gateways":{"kit":{"service":label}},
        "destinations":{"tool_endpoint":label}
    }));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let id = client.open(None).unwrap().session;
    let low = json!({"session":id,"from":0,"ceiling":{"confidentiality":[],"integrity":[]}});
    assert!(client.raw("low", "events.follow", low.clone())["result"].is_object());
    client
        .start(
            &id,
            json!({"role":"context","text":secret,"label":label}),
            None,
        )
        .unwrap();
    let events = client.events("low", |events| events.iter().any(is_end));
    let page = client.raw("page", "events.read", low);
    assert_eq!(page["result"]["events"], json!(events));
    let place = events.iter().position(|e| e["kind"] == "tool-call-outcome");
    let place = place.unwrap();
    // A caller who may read the conversation gets the tool and its input.
    let high = client.raw(
        "high",
        "events.read",
        json!({"session":id,"from":0,"ceiling":label}),
    );
    let record = &high["result"]["events"][place]["body"]["record"];
    assert_eq!(record["tool"], "list_flavors");
    assert_eq!(record["input"]["text"], json!({"note":secret}).to_string());
    let mut ids = Vec::new();
    let mut lines = Vec::new();
    let frames = client.connection.frames();
    assert_eq!(frames.len(), events.len());
    for (i, (event, line)) in events.iter().zip(frames).enumerate() {
        assert!(!line.contains(secret));
        if i > 0 {
            assert_eq!(event["withheld"], true);
            assert!(event.get("body").is_none());
        }
        for member in ["session", "id", "turn", "run"] {
            if let Some(value) = event[member].as_str() {
                ids.push(value.to_owned());
            }
        }
        lines.push(
            line.replace(&format!(r#""time":{}"#, event["time"]), r#""time":0"#)
                .into_bytes(),
        );
    }
    harness_kit::worlds::numbered(lines.iter().map(Vec::as_slice), &ids)
}

#[test]
fn t_run_6_the_low_follow_is_identical_in_two_worlds() {
    assert_eq!(low_frames("private-ordernote"), low_frames("hidden-loaf"));
}

#[test]
fn t_run_6_decisions_and_handles_are_private_on_every_control_reply() {
    let mut script = bakery();
    let outcome = &mut script.calls[1].outcome;
    outcome.raw = Some(harness_records::Content::Inline(json!("raw-bakery-note")));
    outcome.referents.push(serde_json::from_value(json!({
        "identity":"of:kit-order-7781","space":"did:key:z6MkPrivateShop","kind":"order",
        "shape":"an order of two loaves","label":{"confidentiality":[[{"user":"did:key:z6MkReader"}]],"integrity":[]}
    })).unwrap());
    outcome.resources.push(serde_json::from_value(json!({
        "kind":"receipt","locator":"private/receipt/991","retention":"one day","removal":"automatic"
    })).unwrap());
    let world = World::with_endpoint(
        vec![calls("place_order", json!({"loaves":2})), says("Ordered.")],
        script,
        0,
    );
    let mut serving = world.serve();
    let c = &mut serving.client;
    let id = c.open(None).unwrap().session;
    c.order(&id, "Order two.").unwrap();
    let events = c.after_runs(&id, 1);
    assert!(
        events
            .iter()
            .any(|e| e["kind"] == "decision" && e["body"]["verdict"] == "allowed")
    );
    c.get(&id).unwrap();
    assert_eq!(
        c.raw("page", "events.read", json!({"session":id,"from":0}))["result"]["events"],
        json!(events)
    );
    assert!(c.raw("all", "session.list", json!({}))["result"].is_object());
    let sent = json!(c.connection.received()).to_string();
    let path = world.export_directory("raw");
    let files = c.export(&id, &path);
    let raw = String::from_utf8_lossy(&files["events.jsonl"]);
    for marker in [
        "of:kit-order-7781",
        "did:key:z6MkPrivateShop",
        "did:key:z6MkReader",
        "private/receipt/991",
        "raw-bakery-note",
        "slot_digest",
        "\"labels\"",
        "\"raw\"",
    ] {
        assert!(raw.contains(marker), "{marker}");
        assert!(!sent.contains(marker), "{marker}");
    }
    assert!(String::from_utf8_lossy(&files["handles.json"]).contains("of:kit-order-7781"));
    assert!(String::from_utf8_lossy(&files["decisions.jsonl"]).contains("slot_digest"));
    harness_audit::audit(&path, None).unwrap();
    let mut events: Vec<Value> = raw
        .lines()
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    let result = events
        .iter_mut()
        .find(|e| e["kind"] == "tool-call-outcome")
        .unwrap();
    result["body"]["record"]["outcome"]["view"]["text"] = json!("See private/receipt/991");
    let changed: String = events.iter().map(|e| format!("{e}\n")).collect();
    std::fs::write(path.join("events.jsonl"), changed).unwrap();
    assert!(
        harness_audit::audit(&path, None)
            .unwrap_err()
            .starts_with("AGENT-32")
    );
}

#[test]
fn prompt_declarations_bind_retries_messages_and_follow_ups() {
    let world = World::new(vec![held(says("First.")), says("Second.")], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let open =
        json!({"profile":{"name":"main"},"idempotency_key":"declared","promptConfidentiality":[]});
    let first = client.raw("open", "session.open", open.clone());
    let session = &first["result"]["session"]["session"];
    assert!(session.is_string(), "{first}");
    assert_eq!(
        client.raw("retry", "session.open", open.clone())["result"]["session"]["session"],
        *session
    );
    let mut missing = open.clone();
    missing
        .as_object_mut()
        .unwrap()
        .remove("promptConfidentiality");
    assert!(client.raw("missing", "session.open", missing)["error"].is_object());
    for (index, invalid) in [
        json!(null),
        json!("public"),
        json!([[]]),
        json!([{"user":"me"}]),
    ]
    .into_iter()
    .enumerate()
    {
        let reply = client.raw(
            &format!("bad-{index}"),
            "session.open",
            json!({"profile":{"name":"main"},"promptConfidentiality":invalid}),
        );
        assert!(reply["error"].is_object(), "{reply}");
    }
    let parts = json!([{"role":"context","text":"Read."}]);
    let start =
        json!({"session":session,"parts":parts,"promptConfidentiality":[],"idempotency_key":"one"});
    let turn = client.raw("start", "turn.start", start.clone());
    assert!(turn["result"].is_object(), "{turn}");
    assert!(world.gateway.wait_for_step(0, LIMIT));
    let changed =
        json!({"session":session,"parts":parts,"promptConfidentiality":[[{"user":"other"}]]});
    assert!(client.raw("message", "turn.message", changed.clone())["error"].is_object());
    assert!(
        client.raw(
            "ok",
            "turn.message",
            json!({"session":session,"parts":parts,"promptConfidentiality":[]})
        )["result"]
            .is_object()
    );
    world.gateway.release(0);
    let id = SessionId::from(session.as_str().unwrap());
    client.after_runs(&id, 1);
    assert_eq!(
        client.raw("same", "turn.start", start)["result"],
        turn["result"]
    );
    assert!(
        client.raw(
            "turn-retry",
            "turn.start",
            json!({"session":session,"parts":parts,"idempotency_key":"one"})
        )["error"]
            .is_object()
    );
    assert!(client.raw("changed", "turn.start", changed)["error"].is_object());
    assert!(client.say(&id, "No declaration.").is_err());
    assert!(
        client.raw(
            "next",
            "turn.start",
            json!({"session":session,"parts":parts,"promptConfidentiality":[]})
        )["result"]
            .is_object()
    );
    client.after_runs(&id, 2);
    let unknown = client.open(None).unwrap().session;
    assert!(
        client.raw(
            "late",
            "turn.start",
            json!({"session":unknown,"parts":parts,"promptConfidentiality":[]})
        )["error"]
            .is_object()
    );
}

#[test]
fn a_declared_private_prompt_must_fit_before_the_first_model_request() {
    let world = World::new(vec![says("Unreachable.")], json!({}));
    let mut serving = world.serve();
    let client = &mut serving.client;
    let label = json!([[{"user":"baker"}]]);
    let open = client.raw(
        "open",
        "session.open",
        json!({"profile":{"name":"main"},"promptConfidentiality":label}),
    );
    let session = &open["result"]["session"]["session"];
    assert!(session.is_string(), "{open}");
    for (id, parts) in [
        ("private", json!([{"role":"context","text":"Private."}])),
        ("empty", json!([])),
    ] {
        let started = client.raw(
            id,
            "turn.start",
            json!({"session":session,"parts":parts,"promptConfidentiality":label}),
        );
        assert_eq!(started["error"]["class"], "ceiling", "{started}");
    }
    assert!(world.gateway.recorded().is_empty());
}

#[test]
fn an_empty_turn_carries_the_declared_label_through_replay() {
    let label = json!({"confidentiality":[[{"user":"baker"}]],"integrity":[]});
    let world = World::new(
        vec![says("Done.")],
        json!({"ceiling":label,
        "prompt_confidentiality":label["confidentiality"]}),
    );
    let mut serving = world.serve();
    let client = &mut serving.client;
    let session = client.open(None).unwrap().session;
    let started = client.raw("empty", "turn.start", json!({"session":session,"parts":[]}));
    assert!(started["result"].is_object(), "{started}");
    let events = client.after_runs(&session, 1);
    assert_eq!(events.last().unwrap()["kind"], "run-completed");
    let path = world.export_directory("empty");
    let export = client.export(&session, &path);
    assert!(serving.end().success());
    let turn = String::from_utf8_lossy(&export["events.jsonl"])
        .lines()
        .map(|line| serde_json::from_str::<Value>(line).unwrap())
        .find(|e| e["kind"] == "turn-started")
        .unwrap();
    assert_eq!(turn["labels"]["event"], label);
    assert_eq!(turn["labels"]["conversation"], label);
    harness_audit::audit(&path, None).unwrap();
}
