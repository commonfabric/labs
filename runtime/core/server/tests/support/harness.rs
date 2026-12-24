//! Home decisions and harness work over signed directory sockets.
use super::*;
use commonfabric_core_identity::Covered;
use commonfabric_core_server::directory::system::{PROPOSALS, PROPOSALS_SOURCE};
use serde_json::json;

include!("signed.rs");

#[tokio::test]
async fn t_read_9_and_t_effect_18() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, 7)).await);
    let lock = &PROPOSALS.compiled.updated_lock;
    let (saved, _) = save(
        &mut owner,
        home,
        PROPOSALS_SOURCE,
        Some(lock.to_json().unwrap().into_bytes()),
        options(1, Condition::First),
    )
    .await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    let app = Inbox::bind(&mut owner, home, lock).await;
    let panel = include_str!("../../../../shell/src/row/proposals.ts");
    assert!(panel.contains(&lock.lineage));
    assert_eq!(app.description.plan_hash, PROPOSALS.hash());
    assert!(app.description.system);
    for e in &app.description.exports {
        if e.callable.is_some() {
            assert_eq!(
                e.needs_person,
                matches!(e.name.as_str(), "approve" | "reject" | "expire" | "cancel")
            );
        }
    }
    let start = now() - 500;
    let scope = Scope {
        role: Ceiling::Writer,
        spaces: Covered::Only(vec![key(1).did().clone()]),
        verbs: Covered::Only(vec![(app.description.lineage.0, "propose".into())]),
        ..Scope::ALL
    };
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        scope,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (mut agent, _) = server.open(2, vec![link.encode().unwrap()]).await;
    let _first = subscribe(&mut agent, app.app, app.export("proposals")).await;
    let call = |n, name, fields: &[&str]| {
        let mut m = app.call(n, name);
        m.arguments = arguments(
            &fields
                .iter()
                .enumerate()
                .map(|(i, v)| (i as u32, Value::text(&(*v).into())))
                .collect(),
        )
        .unwrap();
        m
    };
    let forged = invoke(
        &mut agent,
        call(
            5,
            "propose",
            &["{}", &did(&id(3)), "spoof", "Order", "bakery", "order"],
        ),
    )
    .await;
    assert!(matches!(forged.replies[0].kind, Outcome::Rejected { .. }));
    for (n, decision) in [(10, "approve"), (20, "reject"), (30, "expire")] {
        let pid = format!("proposal-{n}");
        let args = ["{}", &did(&id(2)), &pid, "Order", "bakery", "order"];
        let offered = invoke(&mut agent, call(n, "propose", &args)).await;
        assert_eq!(result(&offered), &Value::Unit);
        assert_value(&offered.deltas[0].delta, Value::text(&"pending".into()));
        let decide = |n, settlement| {
            let mut m = app.call(n, decision);
            m.arguments = inputs(&decision_inputs(decision, &pid, settlement));
            m
        };
        let denied = invoke(&mut agent, decide(n + 1, "fake")).await;
        assert!(matches!(
            denied.replies[0].kind,
            Outcome::Rejected { .. } | Outcome::Refused { .. }
        ));
        assert!(denied.deltas.is_empty());
        let mut m = decide(n + 2, "receipt");
        let refused = invoke(&mut owner, m.clone()).await;
        assert!(
            matches!(&refused.replies[0].kind,Outcome::Receipt(r) if matches!(r.disposition,Disposition::Refused{..})),
            "{refused:?}"
        );
        m.client_event_id = vec![n + 3; 32];
        let request = commonfabric_core_abi::space::Review {
            request_id: 1,
            space_id: home.0,
            verb_id: m.handler,
        }
        .encode_pattern(app.app.1)
        .unwrap();
        let challenge = Nonce::decode(&exchange(&mut owner, request).await).unwrap();
        let position = subscribe(
            &mut server.connect(1).await,
            app.app,
            app.export("proposals"),
        )
        .await
        .positions
        .space;
        let instance = hex::encode(app.app.1);
        let plan = hex::encode(app.description.plan_hash.0);
        let payload = json!({
            "plan_hash":plan, "template_hash":plan,
            "action_node":m.handler.to_string(),
            "instance":instance, "owning_row":instance,
            "positions":{"space":position},
            "disclosed_digest":hex::encode(content_hash(b"[]")),
            "user_inputs":decision_inputs(decision, &pid, "receipt"),
            "nonce":hex::encode(challenge.nonce),
            "gesture_time":now()
        })
        .to_string();
        let signature = key(1)
            .try_sign(&commonfabric_core_kernel::trusted::SignedGesture::to_be_signed(&payload))
            .unwrap()
            .to_vec();
        m.evidence = Some(
            commonfabric_core_kernel::trusted::SignedGesture {
                payload,
                key: key(1).public_key().to_vec(),
                signature,
            }
            .encode_evidence(),
        );
        let decided = invoke(&mut owner, m).await;
        assert_eq!(result(&decided), &Value::Unit);
        let ServerMessage::Frame(frame) =
            ServerMessage::decode(&receive(&mut agent).await).unwrap()
        else {
            panic!()
        };
        let status = match decision {
            "approve" => "approved",
            "reject" => "rejected",
            _ => "expired",
        };
        assert_value(&frame.deltas[0].delta, Value::text(&status.into()));
    }
    server.stop().await;
}

/// T-READ-9. The mark names the server's own plan. A lock gives an edited
/// source the same lineage, and the same source without it gets another one.
#[tokio::test]
async fn only_the_servers_own_plan_has_the_system_mark() {
    let lock = &PROPOSALS.compiled.updated_lock;
    let edited = PROPOSALS_SOURCE.replace("Agent proposals", "Suggestions");
    assert_ne!(edited, PROPOSALS_SOURCE);
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut s = server.connect(1).await;
    for (n, source, bytes) in [
        (
            1,
            edited.as_str(),
            Some(lock.to_json().unwrap().into_bytes()),
        ),
        (10, PROPOSALS_SOURCE, None),
    ] {
        let home = (id(n), create(&mut s, &genesis(n, 1, 7)).await);
        let same_lineage = bytes.is_some();
        let (saved, _) = save(&mut s, home, source, bytes, options(1, Condition::First)).await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        let lock = std::str::from_utf8(&lock).unwrap();
        let lock = commonfabric_core_compiler::PlanLock::parse(lock).unwrap();
        let described = Inbox::bind(&mut s, home, &lock).await.description;
        assert_eq!(
            described.lineage == PROPOSALS.plan.header.lineage,
            same_lineage
        );
        assert_ne!(described.plan_hash, PROPOSALS.hash());
        assert!(!described.system);
        assert!(described.exports.iter().all(|e| !e.needs_person));
    }
    server.stop().await;
}

/// T-EFFECT-18. The shell signs its confirmation together with the call and
/// asks the server for no nonce. Each refused call differs in one point from
/// the decision that follows it.
#[tokio::test]
async fn a_signed_confirmation_decides_a_home_proposal_once() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, 7)).await);
    let lock = &PROPOSALS.compiled.updated_lock;
    let (saved, _) = save(
        &mut owner,
        home,
        PROPOSALS_SOURCE,
        Some(lock.to_json().unwrap().into_bytes()),
        options(1, Condition::First),
    )
    .await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    let app = Inbox::bind(&mut owner, home, lock).await;
    let propose = |n: u8, proposal: &str| {
        let fields = ["{}", &did(&id(1)), proposal, "Order", "bakery", "order"];
        let mut offer = app.call(n, "propose");
        offer.arguments = texts(&fields);
        offer
    };
    let mut shell = signed_socket(&server).await;
    for (n, verb, other, status) in [
        (10, "approve", "reject", "approved"),
        (20, "reject", "approve", "rejected"),
        (30, "expire", "approve", "expired"),
    ] {
        let proposal = &format!("proposal-{n}");
        let offered = invoke(&mut owner, propose(n, proposal)).await;
        assert_eq!(result(&offered), &Value::Unit);
        let decision = Decision {
            verb,
            proposal,
            confirmed: (verb, proposal),
            view: "proposals",
            settlement: n + 9,
            nonce: n + 9,
        };
        let mut refusals = vec![
            Decision {
                confirmed: (verb, "other"),
                ..decision
            },
            Decision {
                confirmed: (other, proposal),
                ..decision
            },
            Decision {
                view: "[UI]",
                ..decision
            },
        ];
        if n > 10 {
            // The evidence of the previous decision was used.
            refusals.push(Decision {
                nonce: n - 1,
                ..decision
            });
        }
        for (i, refusal) in (1..).zip(refusals) {
            let refused = decide(&mut shell, 1, &app, n + i, refusal).await;
            assert_refused(&refused, ReasonClass::Evidence);
        }
        let decided = decide(&mut shell, 1, &app, n + 9, decision).await;
        assert_eq!(result(&decided), &Value::Unit, "{verb}");
        let stored = rows(&mut owner, app.app, app.export("proposals"), None).await;
        assert_value(&stored, Value::text(&status.into()));
    }

    // Cancels the first decision, which its settlement names.
    let decision = Decision {
        verb: "cancel",
        proposal: "proposal-10",
        confirmed: ("cancel", "proposal-10"),
        view: "proposals",
        settlement: 19,
        nonce: 58,
    };
    let canceled = decide(&mut shell, 1, &app, 58, decision).await;
    assert_eq!(result(&canceled), &Value::Unit);
    let stored = rows(&mut owner, app.app, app.export("proposals"), None).await;
    assert_value(&stored, Value::text(&"canceled".into()));

    // An agent whose scope admits the verb has no gesture to give.
    let proposal = "proposal-40";
    let offered = invoke(&mut owner, propose(40, proposal)).await;
    assert_eq!(result(&offered), &Value::Unit);
    let decision = Decision {
        verb: "approve",
        proposal,
        confirmed: ("approve", proposal),
        view: "proposals",
        settlement: 49,
        nonce: 49,
    };
    let start = now() - 500;
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let mut agent = delegated_socket(server.addr, 2, true, &[link.encode().unwrap()]).await;
    let refused = decide(&mut agent, 2, &app, 41, decision).await;
    assert_refused(&refused, ReasonClass::Policy);

    // Used evidence stays used after a restart.
    drop((owner, shell, agent));
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut shell = signed_socket(&server).await;
    let used = Decision {
        nonce: 39,
        ..decision
    };
    let refused = decide(&mut shell, 1, &app, 42, used).await;
    assert_refused(&refused, ReasonClass::Evidence);
    let decided = decide(&mut shell, 1, &app, 43, decision).await;
    assert_eq!(result(&decided), &Value::Unit);
    server.stop().await;
}

/// T-EFFECT-18. A Home on an earlier release takes the same signed decision,
/// and refuses the same evidence.
#[tokio::test]
async fn a_signed_confirmation_decides_in_an_earlier_release() {
    use commonfabric_core_address::{Entity, parse_lenient};
    use release_cli::{Server, setup};
    let files = tempfile::tempdir().unwrap();
    let root = files.path();
    let cli = setup(root);
    let s = Server::start(root, &cli);
    let home = s.call(1, &["home", "create"]);
    let base = home["address"].as_str().unwrap();
    let catalog = base.replace(did(&id(1)).as_str(), did(&id(9)).as_str());
    let lock = &PROPOSALS.compiled.updated_lock;
    let source = PROPOSALS_SOURCE.replace("Agent proposals", "Suggestions");
    fs::write(root.join("main.tsx"), source).unwrap();
    fs::write(root.join("main.lock"), lock.to_json().unwrap()).unwrap();
    let save = ["save", &catalog, "main.tsx", "--lock", "main.lock"];
    s.call(9, &[&save[..], &["--revision", "1"]].concat());
    s.call(9, &["publish", &catalog, &lock.lineage, "--offer-source"]);
    s.call(1, &["wake-followers", &catalog, &lock.lineage]);
    s.call(1, &["unfollow", base, &lock.lineage]);
    drop(s);

    let s = Server::start(root, &cli);
    let addr = s.origin["ws://".len()..].parse().unwrap();
    let inbox = parse_lenient(home["proposals"].as_str().unwrap(), None).unwrap();
    let Some(Entity::Row(instance)) = inbox.entity() else {
        panic!("{home}")
    };
    let (mut owner, _) = open_at(addr, 1, vec![], None).await;
    let describe = Describe {
        space: id(1),
        instance: *instance,
        request_id: 1,
    };
    let reply = exchange(&mut owner, describe.encode().unwrap()).await;
    let description = Described::decode(&reply).unwrap();
    assert!(description.system);
    assert_ne!(description.plan_hash, PROPOSALS.hash());
    let app = Inbox {
        app: (id(1), *instance),
        input: 0,
        description,
    };
    let proposal = "proposal-10";
    let mut offer = app.call(10, "propose");
    offer.arguments = texts(&["{}", &did(&id(1)), proposal, "Order", "bakery", "order"]);
    assert_eq!(result(&invoke(&mut owner, offer).await), &Value::Unit);
    let decision = Decision {
        verb: "approve",
        proposal,
        confirmed: ("approve", proposal),
        view: "proposals",
        settlement: 19,
        nonce: 19,
    };
    let mut shell = delegated_socket(addr, 1, true, &[]).await;
    for (n, refusal) in [
        Decision {
            confirmed: ("approve", "other"),
            ..decision
        },
        Decision {
            view: "[UI]",
            ..decision
        },
    ]
    .into_iter()
    .enumerate()
    {
        let refused = decide(&mut shell, 1, &app, 11 + n as u8, refusal).await;
        assert_refused(&refused, ReasonClass::Evidence);
    }
    let decided = decide(&mut shell, 1, &app, 19, decision).await;
    assert_eq!(result(&decided), &Value::Unit);
    let stored = rows(&mut owner, app.app, app.export("proposals"), None).await;
    assert_value(&stored, Value::text(&"approved".into()));

    // Without the lock the server cannot tell what a decision has to name. A
    // confirmation that names nothing is refused as well.
    drop((owner, shell, s));
    let db = rusqlite::Connection::open(release_cli::database(root, &catalog)).unwrap();
    let lost = "UPDATE plans SET has_files=0 WHERE hash=?";
    let changed = db.execute(lost, [app.description.plan_hash.0]).unwrap();
    assert_eq!(changed, 1);
    drop(db);
    let s = Server::start(root, &cli);
    let addr = s.origin["ws://".len()..].parse().unwrap();
    let mut shell = delegated_socket(addr, 1, true, &[]).await;
    for (n, proposal) in [(20, "other"), (21, "")] {
        let decision = Decision {
            proposal,
            confirmed: ("approve", proposal),
            nonce: n,
            ..decision
        };
        let refused = decide(&mut shell, 1, &app, n, decision).await;
        assert_refused(&refused, ReasonClass::Policy);
    }
}

/// A call to decide `proposal` with `verb`, and what the person confirmed: the
/// verb, the proposal and the view that showed it. An approval also names the
/// plan of the target that the person was shown. Where `proposal` is empty,
/// neither the call nor the confirmation has an argument.
#[derive(Clone, Copy)]
struct Decision<'a> {
    verb: &'a str,
    proposal: &'a str,
    confirmed: (&'a str, &'a str),
    view: &'a str,
    settlement: u8,
    nonce: u8,
}

fn assert_refused(frame: &FrameMessage, class: ReasonClass) {
    let reason = match &frame.replies[0].kind {
        Outcome::Rejected { reason } => reason,
        Outcome::Receipt(r) => match &r.disposition {
            Disposition::Refused { reason } => reason,
            other => panic!("{other:?}"),
        },
        other => panic!("{other:?}"),
    };
    assert_eq!(reason.class(), class);
}

/// Reads the view once on a subscription of its own, then signs and sends the
/// decision, as `proposalEvent` of the shell does.
async fn decide(
    (socket, session): &mut (Socket, wire::Session),
    signer: u8,
    app: &Inbox,
    n: u8,
    decision: Decision<'_>,
) -> FrameMessage {
    let request = SubscribeMessage {
        sub_id: n.into(),
        request_id: n.into(),
        space: app.app.0.to_vec(),
        instance: app.app.1.to_vec(),
        view: app.export(decision.view),
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 20,
        },
        held_plan_hashes: vec![],
        positions: None,
        include_changes: false,
        session_values: vec![],
    };
    let once = ReadOptions {
        once: true,
        ..Default::default()
    };
    let request = request.encode_read(&once).unwrap();
    socket.send(Message::Binary(request.into())).await.unwrap();
    let first = loop {
        match ServerMessage::decode(&receive(socket).await).unwrap() {
            ServerMessage::First(first) => break first,
            ServerMessage::Frame(_) => {}
            other => panic!("{other:?}"),
        }
    };
    let mut signed = confirmation(app, &first, n, decision);
    signed.session_slot = session.session_slot;
    let payload = signed.payload(session.session_anchor, None, sha256);
    signed.signature = key(signer)
        .try_sign_cose(&payload.unwrap())
        .unwrap()
        .to_vec();
    let signed = signed.encode().unwrap();
    socket.send(Message::Binary(signed.into())).await.unwrap();
    loop {
        let (frame, _) = FrameMessage::decode_batch(&receive(socket).await).unwrap();
        if !frame.replies.is_empty() {
            return frame;
        }
    }
}

fn texts(fields: &[&str]) -> Vec<u8> {
    arguments(
        &fields
            .iter()
            .enumerate()
            .map(|(i, v)| (i as u32, Value::text(&(*v).into())))
            .collect(),
    )
    .unwrap()
}

/// The arguments of a decision, in the order of their numbers.
fn decision_inputs<'a>(
    verb: &str,
    proposal: &'a str,
    settlement: &'a str,
) -> std::collections::BTreeMap<&'static str, &'a str> {
    if proposal.is_empty() {
        return Default::default();
    }
    let mut inputs: std::collections::BTreeMap<_, _> =
        [("proposalId", proposal), ("settlement", settlement)].into();
    if verb == "approve" {
        inputs.insert("plan", "shown");
    }
    inputs
}

fn inputs(named: &std::collections::BTreeMap<&str, &str>) -> Vec<u8> {
    texts(&named.values().copied().collect::<Vec<_>>())
}

/// The unsigned invocation of a decision on the delivery `first`.
fn confirmation(app: &Inbox, first: &FirstMessage, n: u8, decision: Decision<'_>) -> wire::Signed {
    use commonfabric_core_kernel::trusted::interaction::{
        Binding, Review, discloses_digest, snapshot_digest,
    };
    let instance = app.app.1;
    let plan = app.description.plan_hash.0;
    let created = now();
    let settlement = hex::encode([decision.settlement; 32]);
    let (verb, proposal) = decision.confirmed;
    let confirmed = decision_inputs(verb, proposal, &settlement);
    let action_node = app.export(verb);
    let mut positions = json!({"space":first.positions.space});
    let mut rendered_positions = first.positions.space.to_le_bytes().to_vec();
    if let Some(user) = first.positions.user {
        positions["user"] = json!(user);
        rendered_positions.extend(user.to_le_bytes());
    }
    let payload = json!({
        "plan_hash":hex::encode(plan), "template_hash":hex::encode(plan),
        "action_node":action_node.to_string(),
        "instance":hex::encode(instance), "owning_row":hex::encode(instance),
        "positions":positions,
        "disclosed_digest":hex::encode(content_hash(b"[]")),
        "user_inputs":confirmed,
        "nonce":hex::encode([decision.nonce; 32]),
        "gesture_time":created
    })
    .to_string();
    let mut path = first.sub_id.to_le_bytes().to_vec();
    path.extend(app.export(decision.view).to_le_bytes());
    path.extend(payload.as_bytes());
    let bindings: Vec<_> = confirmed
        .iter()
        .map(|(name, value)| Binding {
            name: name.as_bytes(),
            value: value.as_bytes(),
            label: &[],
            provenance: &[],
            threshold: &[],
        })
        .collect();
    let review = Review {
        template_hash: plan,
        action_node,
        path,
        instance_handle: instance.to_vec(),
        row_handle: instance.to_vec(),
        rendered_positions,
        render_seq: first.seq,
        snapshot_digest: snapshot_digest(&[], sha256).unwrap(),
        discloses_digest: discloses_digest(&[], sha256).unwrap(),
        inputs_digest: discloses_digest(&bindings, sha256).unwrap(),
    };
    wire::Signed {
        request_id: n.into(),
        session_slot: 0,
        space: key(1).public_key().to_vec(),
        signature: vec![],
        body: wire::Body::Invoke(wire::Invocation {
            client_event_id: vec![n; 32],
            event_seq: n.into(),
            created_at_ms: created,
            branch: None,
            action: wire::Action::Event(Box::new(wire::Event {
                target: wire::Target {
                    instance,
                    handler: app.export(decision.verb),
                    owning_row: None,
                },
                plan_hash: plan,
                arguments: inputs(&decision_inputs(
                    decision.verb,
                    decision.proposal,
                    &settlement,
                )),
                authority: wire::Authority::Reviewed(Box::new(review)),
                dependencies: vec![],
                session_scope_values: vec![0; 4],
                sealed_burst: None,
                after_burst_id: None,
            })),
        }),
    }
}
