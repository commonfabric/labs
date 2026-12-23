//! Home decisions and harness work over signed directory sockets.
use super::*;
use commonfabric_core_identity::Covered;
use commonfabric_core_server::directory::system::{PROPOSALS, PROPOSALS_SOURCE};
use serde_json::json;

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
                matches!(e.name.as_str(), "approve" | "reject" | "expire")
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
        let denied = invoke(&mut agent, call(n + 1, decision, &[&pid, "fake"])).await;
        assert!(matches!(
            denied.replies[0].kind,
            Outcome::Rejected { .. } | Outcome::Refused { .. }
        ));
        assert!(denied.deltas.is_empty());
        let mut m = call(n + 2, decision, &[&pid, "receipt"]);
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
            "action_node":format!("{decision} proposal"),
            "instance":instance, "owning_row":instance,
            "positions":{"space":position},
            "disclosed_digest":hex::encode(content_hash(b"[]")),
            "user_inputs":{"proposalId":pid,"settlement":"receipt"},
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
