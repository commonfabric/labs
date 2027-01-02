//! Signed sessions on the production directory listener.
use super::*;
use commonfabric_core_abi::session::{Closing, Further, RELEASE_SESSION, Routing, release};
use commonfabric_core_identity::{Covered, ReadDelegation, ReadsFor, Revocation, cose};
use commonfabric_core_server::directory::sharded_path;
use commonfabric_core_server::lifecycle::renew_bytes;
use serde_json::json;

pub(super) fn control() -> Vec<u8> {
    Delegation::issue(
        &key(2),
        key(1).did().clone(),
        None,
        Kind::Represents,
        Scope::ALL,
        0,
        None,
    )
    .unwrap()
    .encode()
    .unwrap()
}

async fn further(
    s: &mut Socket,
    server: &Binary,
    chain: Vec<Vec<u8>>,
    reads_for: Option<&[u8]>,
) -> (u32, Control) {
    further_at(s, server.1, chain, reads_for).await
}

pub(super) async fn further_at(
    s: &mut Socket,
    addr: SocketAddr,
    chain: Vec<Vec<u8>>,
    reads_for: Option<&[u8]>,
) -> (u32, Control) {
    further_with_features(s, addr, chain, reads_for, vec![]).await
}

async fn further_with_features(
    s: &mut Socket,
    addr: SocketAddr,
    chain: Vec<Vec<u8>>,
    reads_for: Option<&[u8]>,
    requires: Vec<String>,
) -> (u32, Control) {
    let reply = exchange(s, Further.encode()).await;
    let Control::Challenge {
        nonce, identity, ..
    } = Control::decode(&reply).unwrap()
    else {
        panic!("Missing challenge")
    };
    let socket::Detached {
        chain,
        grant: reads_for,
        keys,
    } = socket::detach(&chain, reads_for);
    let reads_for = reads_for.as_deref();
    let open = Control::Open(Open {
        kind: ClientKind::Row,
        understands: std::iter::once("base".into())
            .chain(requires.iter().cloned())
            .collect(),
        requires,
        client_nonce: [7; 16],
        keys,
        signing_key: key(1).public_key().to_vec(),
        signature: open_proof(&key(1), &nonce, &identity, &addr.to_string()).unwrap(),
        chain,
        scope: None,
        client: None,
    });
    let bytes = Routing {
        reads_for,
        ..Default::default()
    }
    .attach(open.encode().unwrap())
    .unwrap();
    let result = exchange(s, bytes).await;
    let route = Routing::decode(&result).unwrap();
    (route.session, Control::decode(&result).unwrap())
}

pub(super) async fn routed(s: &mut Socket, session: u32, bytes: Vec<u8>) -> Vec<u8> {
    let reply = exchange(
        s,
        Routing {
            session,
            ..Default::default()
        }
        .attach(bytes)
        .unwrap(),
    )
    .await;
    assert_eq!(Routing::decode(&reply).unwrap().session, session);
    reply
}

fn event_bytes(m: EventMessage) -> Vec<u8> {
    ClientMessage::Event(m).encode().unwrap()
}

async fn compare_world(dir: &Path, app: &Inbox, shared: bool) -> Vec<Vec<u8>> {
    let server = Binary::launch(dir, json!({}));
    let mut person = server.socket(1).await;
    let mut observer = server.socket(3).await;
    let mut separate = None;
    if shared {
        assert!(
            matches!(further(&mut person,&server,vec![control()],None).await,(1,Control::Welcome{principal,..}) if principal==did(&id(2)))
        );
        // The last byte of the signature, which the byte string of the
        // issuer's key follows.
        let mut invalid = control();
        let at = invalid.len() - cose::KEY_ITEM_BYTES - 1;
        invalid[at] ^= 1;
        assert!(matches!(
            further(&mut person, &server, vec![invalid], None).await,
            (_, Control::Refused { .. })
        ));
        assert!(matches!(
            Control::decode(
                &routed(
                    &mut person,
                    99,
                    subscription(app.app.0, app.app.1, app.export("items"))
                )
                .await
            ),
            Some(Control::Refused { .. })
        ));
    } else {
        let (socket, reply) = open_at(server.1, 1, vec![control()], None).await;
        assert!(matches!(reply, Control::Welcome { .. }));
        separate = Some(socket);
    }
    let view = || subscription(app.app.0, app.app.1, app.export("items"));
    let mut seen = vec![exchange(&mut observer, view()).await];
    assert!(matches!(
        ServerMessage::decode(&seen[0]),
        Ok(ServerMessage::First(_))
    ));
    let record = invoke(&mut person, app.call(30, "record")).await;
    assert_eq!(result(&record), &Value::Unit);
    app.assert_items(&mut person, None, &["recorded"]).await;
    let profile = separate.as_mut().unwrap_or(&mut person);
    let session = u32::from(shared);
    let bytes = routed(profile, session, view()).await;
    let ServerMessage::First(first) = ServerMessage::decode(&bytes).unwrap() else {
        panic!()
    };
    assert_value(&first.rows, Value::Array(vec![]));
    let reply = routed(profile, session, event_bytes(app.call(31, "record"))).await;
    let frame = FrameMessage::decode_batch(&reply).unwrap().0;
    assert!(
        !matches!(frame.replies.first().map(|r|&r.kind),Some(Outcome::Receipt(o)) if matches!(o.disposition,Disposition::Committed{..}))
    );
    let reply = routed(profile, session, event_bytes(app.call(32, "deliver"))).await;
    assert_eq!(
        result(&FrameMessage::decode_batch(&reply).unwrap().0),
        &Value::Unit
    );
    app.assert_items(&mut person, None, &["recorded", "delivered"])
        .await;
    observer
        .send(Message::Binary(event_bytes(app.call(33, "record")).into()))
        .await
        .unwrap();
    loop {
        let bytes = receive(&mut observer).await;
        let frame = FrameMessage::decode_batch(&bytes).unwrap().0;
        seen.push(bytes);
        if !frame.outcomes.is_empty() {
            break;
        }
    }
    seen
}

#[tokio::test]
async fn release_session_drains_the_route_and_reuses_the_socket() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let features = vec!["base".into(), RELEASE_SESSION.into()];
    let (mut socket, first) = open_features(server.addr, 1, vec![], None, vec![], features).await;
    let Control::Welcome {
        offers,
        renewal_nonce,
        ..
    } = first
    else {
        panic!()
    };
    assert!(offers.iter().any(|name| name == RELEASE_SESSION));
    assert!(matches!(
        further_with_features(&mut socket, server.addr, vec![], None, vec![RELEASE_SESSION.into()]).await,
        (1, Control::Welcome { offers, .. }) if offers.iter().any(|name| name == RELEASE_SESSION)
    ));

    assert_eq!(server.sessions.active(), 2);
    let released = Control::Closing {
        reason: Closing::Restart,
        retry_after_ms: None,
    };
    let reply = exchange(&mut socket, release(1).unwrap()).await;
    assert_eq!(Routing::decode(&reply).unwrap().session, 1);
    assert_eq!(Control::decode(&reply), Some(released.clone()));
    assert_eq!(server.sessions.active(), 1);
    // The first session can still renew. Its reply precedes the last release.
    let renewal = Control::Renew {
        signature: key(1)
            .try_sign_cose(&renew_bytes(&renewal_nonce))
            .unwrap()
            .to_vec(),
    };
    socket
        .send(Message::Binary(renewal.encode().unwrap().into()))
        .await
        .unwrap();
    socket
        .send(Message::Binary(release(0).unwrap().into()))
        .await
        .unwrap();
    assert!(matches!(
        Control::decode(&receive(&mut socket).await),
        Some(Control::Renewed { .. })
    ));
    assert_eq!(Control::decode(&receive(&mut socket).await), Some(released));

    assert_eq!(server.sessions.active(), 0);
    // A close can race requests already on the wire. The next response
    // must be the challenge for the new handshake, even for slot zero.
    for bytes in [
        release(1).unwrap(),
        renewal.encode().unwrap(),
        release(0).unwrap(),
    ] {
        socket.send(Message::Binary(bytes.into())).await.unwrap();
    }
    // A connection without leases accepts another handshake with a fresh slot.
    assert!(matches!(
        further_at(&mut socket, server.addr, vec![], None).await,
        (2, Control::Welcome { .. })
    ));
    drop(socket);
    server.stop().await;
}

#[tokio::test]
async fn release_session_requires_negotiation() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut socket, first) = open_at(server.addr, 1, vec![], None).await;
    let Control::Welcome {
        offers,
        renewal_nonce,
        ..
    } = first
    else {
        panic!()
    };
    assert!(!offers.iter().any(|name| name == RELEASE_SESSION));
    socket
        .send(Message::Binary(release(0).unwrap().into()))
        .await
        .unwrap();
    let renewal = Control::Renew {
        signature: key(1)
            .try_sign_cose(&renew_bytes(&renewal_nonce))
            .unwrap()
            .to_vec(),
    };
    assert!(matches!(
        Control::decode(&exchange(&mut socket, renewal.encode().unwrap()).await),
        Some(Control::Renewed { .. })
    ));
    drop(socket);
    server.stop().await;
}

/// Opens a further session as `signer`, which names its key by
/// `signing_key`. With `unbound`, the `open` carries an interaction binding
/// for another handshake, which the server refuses after it has verified
/// the proof.
async fn further_as(
    s: &mut Socket,
    addr: SocketAddr,
    signer: u8,
    signing_key: Vec<u8>,
    unbound: bool,
) -> Control {
    let reply = exchange(s, Further.encode()).await;
    let Control::Challenge {
        nonce, identity, ..
    } = Control::decode(&reply).unwrap()
    else {
        panic!("Missing challenge")
    };
    let open = Control::Open(Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce: [7; 16],
        keys: vec![],
        signing_key,
        signature: open_proof(&key(signer), &nonce, &identity, &addr.to_string()).unwrap(),
        chain: vec![],
        scope: None,
        client: None,
    })
    .encode()
    .unwrap();
    let open = if unbound {
        commonfabric_core_protocol::interaction::Session {
            session_slot: 0,
            session_anchor: [9; 32],
            welcome: None,
        }
        .attach(&open)
        .unwrap()
    } else {
        open
    };
    let bytes = Routing::default().attach(open).unwrap();
    Control::decode(&exchange(s, bytes).await).unwrap()
}

#[tokio::test]
async fn t_conn_14_a_refused_open_presents_no_key() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::configured(dir.path(), json!({}), json!({"max_sessions":3}));
    let (mut s, _) = open_at(server.1, 1, vec![], None).await;
    let full = key(3).public_key().to_vec();
    let thumbprint = commonfabric_core_identity::key_thumbprint(key(3).public_key()).to_vec();

    // The proof verifies and the session is refused for its binding.
    assert!(matches!(
        further_as(&mut s, server.1, 3, full.clone(), true).await,
        Control::Refused { .. }
    ));
    // The server welcomed no session that presented the key, so the
    // connection cannot name it by thumbprint.
    assert!(matches!(
        further_as(&mut s, server.1, 3, thumbprint.clone(), false).await,
        Control::Refused { .. }
    ));
    assert!(matches!(
        further_as(&mut s, server.1, 3, full, false).await,
        Control::Welcome { .. }
    ));
    assert!(matches!(
        further_as(&mut s, server.1, 3, thumbprint, false).await,
        Control::Welcome { .. }
    ));
}

#[tokio::test]
async fn t_conn_14() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(
        dir.path(),
        json!({"creators":{(did(&id(1))):3,(did(&id(2))):1}}),
    );
    // The issuer of the control delegation needs a local revocation authority.
    create(&mut server.socket(2).await, &genesis(2, 2, 7)).await;
    let mut owner = server.socket(1).await;
    let space = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let app = Inbox::install(&mut owner, space).await;
    for n in [2, 3] {
        commit(
            &mut owner,
            space,
            n + 5,
            SpaceVerb::Grant(person(n), Role::Writer),
        )
        .await;
    }
    drop(owner);
    drop(server);
    let other = tempfile::tempdir().unwrap();
    copy_world(dir.path(), other.path());
    assert_eq!(
        compare_world(dir.path(), &app, true).await,
        compare_world(other.path(), &app, false).await
    );

    let server = Binary::configured(
        dir.path(),
        json!({}),
        json!({"max_sessions":2,"represents_ms":2000}),
    );
    let (mut s, welcome) = open_at(server.1, 1, vec![], None).await;
    let Control::Welcome { renewal_nonce, .. } = welcome else {
        panic!()
    };
    let device = |duration| {
        let start = now();
        Delegation::issue(
            &key(2),
            key(1).did().clone(),
            Some(key(99).did().clone()),
            Kind::Represents,
            Scope::ALL,
            start,
            Some(start + duration),
        )
        .unwrap()
        .encode()
        .unwrap()
    };
    assert!(matches!(
        further(&mut s, &server, vec![device(2001)], None).await,
        (_, Control::Refused { .. })
    ));
    assert!(matches!(
        further(&mut s, &server, vec![device(1500)], None).await,
        (1, Control::Welcome { .. })
    ));
    assert!(matches!(
        Control::decode(&exchange(&mut s, Further.encode()).await),
        Some(Control::Refused { .. })
    ));
    let closing = receive(&mut s).await;
    assert_eq!(Routing::decode(&closing).unwrap().session, 1);
    assert!(matches!(
        Control::decode(&closing),
        Some(Control::Closing {
            reason: Closing::Authority,
            ..
        })
    ));
    let renewal = Control::Renew {
        signature: key(1)
            .try_sign_cose(&renew_bytes(&renewal_nonce))
            .unwrap()
            .to_vec(),
    };
    assert!(matches!(
        Control::decode(&exchange(&mut s, renewal.encode().unwrap()).await),
        Some(Control::Renewed { .. })
    ));
    assert!(matches!(
        further(&mut s, &server, vec![control()], None).await,
        (2, Control::Welcome { .. })
    ));
}

#[tokio::test]
async fn bounded_reads_allow_public_events_and_outcomes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), json!({}));
    let mut owner = server.socket(1).await;
    let room = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let app = Inbox::install(&mut owner, room).await;
    commit(
        &mut owner,
        room,
        29,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    let scope = Scope {
        reads: Some(vec![]),
        ..Scope::ALL
    };
    let (mut bounded, welcome) = open_at(server.1, 1, vec![], Some(scope.encode().unwrap())).await;
    assert!(matches!(welcome, Control::Welcome { .. }));
    let call = app.call(30, "record");
    let query = OutcomeQuery {
        request_id: 9,
        space_id: room.0,
        target: call.outcome_target().unwrap(),
        client_event_id: [30; 32],
    }
    .encode()
    .unwrap();
    assert_eq!(result(&invoke(&mut bounded, call).await), &Value::Unit);
    assert!(matches!(
        Settled::decode(&exchange(&mut bounded, query).await)
            .unwrap()
            .state,
        SettledState::Found(_)
    ));
}

#[tokio::test]
async fn t_ident_14() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(
        dir.path(),
        json!({"creators":{(did(&id(1))):3,(did(&id(2))):1}}),
    );
    // The issuer of the control delegation needs a local revocation authority.
    create(&mut server.socket(2).await, &genesis(2, 2, 7)).await;
    let mut owner = server.socket(1).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, 7)).await);
    let app = Inbox::install(&mut owner, home).await;
    assert_eq!(
        result(&invoke(&mut owner, app.call(3, "record")).await),
        &Value::Unit
    );
    let start = now() - 1000;
    let device = Delegation::issue(
        &key(1),
        key(4).did().clone(),
        Some(key(99).did().clone()),
        Kind::Represents,
        Scope::ALL,
        start,
        Some(start + 60000),
    )
    .unwrap();
    let record = event(
        home,
        4,
        SpaceVerbId::RecordDelegation,
        one(device.encode().unwrap()),
        None,
    );
    assert_eq!(result(&invoke(&mut owner, record).await), &Value::Unit);
    let listing = rows(&mut owner, home, 14, None).await;
    assert_value(&listing, Value::Bytes(device.id.to_vec()));
    let grant = ReadDelegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        ReadsFor,
        Scope {
            spaces: Covered::Only(vec![key(1).did().clone()]),
            role: Ceiling::Reader,
            further: false,
            verbs: Covered::Only(vec![]),
            reads: None,
        },
        start,
        Some(start + 60000),
    )
    .unwrap();
    let bytes = grant.encode().unwrap();
    let mut bad = bytes.clone();
    let at = bad.len() - cose::KEY_ITEM_BYTES - 1;
    bad[at] ^= 1;
    assert!(matches!(
        further(&mut owner, &server, vec![control()], Some(&bad)).await,
        (_, Control::Refused { .. })
    ));
    assert!(matches!(
        further(&mut owner, &server, vec![], Some(&bytes)).await,
        (_, Control::Refused { .. })
    ));
    assert!(matches!(
        further(&mut owner, &server, vec![control()], Some(&bytes)).await,
        (1, Control::Welcome { .. })
    ));
    let view = || subscription(app.app.0, app.app.1, app.export("summary"));
    let reply = routed(&mut owner, 1, view()).await;
    assert!(matches!(
        ServerMessage::decode(&reply),
        Ok(ServerMessage::First(_))
    ));
    let refused = routed(&mut owner, 1, event_bytes(app.call(5, "deliver"))).await;
    let frame = FrameMessage::decode_batch(&refused).unwrap().0;
    assert!(
        matches!(
            frame.replies[0].kind,
            Outcome::Rejected { .. } | Outcome::Refused { .. }
        ),
        "{frame:?}"
    );
    let proof = Revocation::sign(&key(1), key(1).did().clone(), Target::Id(grant.id)).unwrap();
    let revoke = event(
        home,
        6,
        SpaceVerbId::RevokeDelegation,
        one(proof.encode().unwrap()),
        None,
    );
    let agent = Delegation::issue(
        &key(1),
        key(5).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 60000),
    )
    .unwrap();
    let (mut agent, reply) = open_at(server.1, 5, vec![agent.encode().unwrap()], None).await;
    assert!(matches!(reply, Control::Welcome { .. }));
    // The agent can deliver the issuer's signature but its own cannot
    // revoke the person's delegation.
    let own = Revocation::sign(&key(5), key(5).did().clone(), Target::Id(grant.id)).unwrap();
    let invalid = event(
        home,
        7,
        SpaceVerbId::RevokeDelegation,
        one(own.encode().unwrap()),
        None,
    );
    let denied = invoke(&mut agent, invalid).await;
    assert!(
        matches!(
            denied.replies[0].kind,
            Outcome::Rejected { .. } | Outcome::Refused { .. }
        ),
        "{denied:?}"
    );
    owner
        .send(Message::Binary(event_bytes(revoke).into()))
        .await
        .unwrap();
    let mut replies = [receive(&mut owner).await, receive(&mut owner).await];
    replies.sort_by_key(|b| Routing::decode(b).unwrap().session);
    assert_eq!(
        result(&FrameMessage::decode_batch(&replies[0]).unwrap().0),
        &Value::Unit
    );
    assert_eq!(Routing::decode(&replies[1]).unwrap().session, 1);
    assert!(matches!(
        Control::decode(&replies[1]),
        Some(Control::Closing {
            reason: Closing::Authority,
            ..
        })
    ));
    app.assert_items(&mut owner, None, &["recorded"]).await;
    drop(server);
    let server = Binary::launch(dir.path(), json!({}));
    let mut owner = server.socket(1).await;
    assert!(matches!(
        further(&mut owner, &server, vec![control()], Some(&bytes)).await,
        (_, Control::Refused { .. })
    ));
}

pub(super) async fn install_pattern(
    owner: &mut Socket,
    target: Space,
    text: &str,
    reserved: Option<Vec<u8>>,
) -> Inbox {
    let root = reserved.is_some();
    let (saved, _) = save(owner, target, text, reserved, options(1, Condition::First)).await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let lock: commonfabric_core_compiler::PlanLock = serde_json::from_slice(&lock).unwrap();
    let args = arguments(
        &[
            (1, Value::Bytes(hex::decode(lock.lineage).unwrap())),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(root)),
        ]
        .into(),
    )
    .unwrap();
    let created = invoke(
        owner,
        event(target, 2, SpaceVerbId::Instantiate, args, None),
    )
    .await;
    let Value::Bytes(instance) = result(&created) else {
        panic!()
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let description = Described::decode(
        &exchange(
            owner,
            Describe {
                space: app.0,
                instance: app.1,
                request_id: 1,
            }
            .encode()
            .unwrap(),
        )
        .await,
    )
    .unwrap();
    Inbox {
        app,
        description,
        input: 0,
    }
}

const HOME: &str = r#"
import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State={note:Default<string,"">};
const set=handler<{},State>((_,s)=>{s.note="violet";});
export const Home=pattern((s:PatternState<State>)=>({note:s.note,alias:"person",set:set(s)}));
"#;
const CONSUMER: &str = r#"
import {pattern,handler,type PatternState,type Default,type Wish,type MaxConfidentiality} from '@commonfabric/pattern-language';
type State={alias?:Wish<string,"home","alias">;note?:Wish<string,"home","note">;copies:MaxConfidentiality<Default<{value:string}[],[]>,readonly [{type:"https://commonfabric.org/cfc/atom/User";subject:"PERSON"}]>};
const copy=handler<{},State>((_,s)=>{const value=s.note;if(value!==undefined){s.copies.push({value});}});
export const Consumer=pattern((s:PatternState<State>)=>({publicValue:"public",alias:s.alias,current:s.note,copies:s.copies.map(r=>r.value),copy:copy(s)}));
"#;

fn private_note(path: &Path, text: &str) {
    use commonfabric_core_kernel::{Atom, Label};
    use commonfabric_core_store::{binding::Store, labels::LabelStore, schema::Value as Stored};
    let mut store =
        Store::open(sharded_path(&path.join("spaces/data"), id(1)).join("space.sqlite")).unwrap();
    let (relation, mut row) = store
        .reader()
        .unwrap()
        .read(|s| {
            for relation in s.relations() {
                if let Some(row) = s.scan_relation(relation)?.pop() {
                    return Ok((relation, row));
                }
            }
            panic!("Missing private note")
        })
        .unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    labels
        .write(&mut store, |tx| {
            let private = tx.intern_class(Label {
                confidentiality: vec![vec![Atom::User(did(&id(1)))]],
                ..Default::default()
            })?;
            let (&field, value) = row.fields.iter_mut().next().unwrap();
            *value = Stored::text(&text.into());
            row.field_labels.insert(field, private);
            tx.upsert_row(relation, &row)
        })
        .unwrap();
}

async fn private_world(dir: &Path, home: &Inbox, consumer: &Inbox, text: &str) -> Vec<Vec<u8>> {
    private_note(dir, text);
    let server = Binary::launch(dir, json!({}));
    let mut s = server.socket(1).await;
    let labeled = |bytes: &[u8]| {
        for value in [text, &did(&id(1))] {
            let encoded = value
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>();
            assert!(
                bytes.windows(encoded.len()).any(|v| v == encoded),
                "missing {value} on private projection"
            );
        }
    };
    let mut observer = server.socket(3).await;
    let copies = || subscription(consumer.app.0, consumer.app.1, consumer.export("copies"));
    let mut seen = vec![exchange(&mut observer, copies()).await];
    assert!(matches!(
        ServerMessage::decode(&seen[0]),
        Ok(ServerMessage::Refusal(_))
    ));
    seen.push(
        exchange(
            &mut observer,
            subscription(
                consumer.app.0,
                consumer.app.1,
                consumer.export("publicValue"),
            ),
        )
        .await,
    );
    assert!(matches!(
        ServerMessage::decode(&seen[1]),
        Ok(ServerMessage::First(_))
    ));
    let grant = ReadDelegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        ReadsFor,
        Scope {
            spaces: Covered::Only(vec![key(1).did().clone()]),
            role: Ceiling::Reader,
            further: false,
            verbs: Covered::Only(vec![]),
            reads: None,
        },
        now() - 3000,
        Some(now() + 60000),
    )
    .unwrap()
    .encode()
    .unwrap();
    assert!(matches!(
        further(&mut s, &server, vec![control()], Some(&grant)).await,
        (1, Control::Welcome { .. })
    ));
    for (app, name) in [(home, "note"), (consumer, "current")] {
        let reply = routed(
            &mut s,
            1,
            subscription(app.app.0, app.app.1, app.export(name)),
        )
        .await;
        let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
            panic!("refused {name}")
        };
        labeled(&first.rows);
    }
    let alias = routed(
        &mut s,
        1,
        subscription(consumer.app.0, consumer.app.1, consumer.export("alias")),
    )
    .await;
    let ServerMessage::First(first) = ServerMessage::decode(&alias).unwrap() else {
        panic!("refused alias")
    };
    assert!(
        first
            .rows
            .windows(14)
            .any(|b| b == b"p\0r\0o\0f\0i\0l\0e\0")
    );
    let reply = routed(&mut s, 1, event_bytes(consumer.call(20, "copy"))).await;
    // The Home grant covers the input. The handler branches on the
    // private note, so the profile cannot read the disposition of its
    // event in the other space (IDENT-24, CALL-16).
    let frame = FrameMessage::decode_batch(&reply).unwrap().0;
    let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
        panic!("{frame:?}")
    };
    assert_eq!(receipt.disposition, Disposition::Undisclosed);
    assert!(receipt.observation.is_none());
    let reply = routed(&mut s, 0, copies()).await;
    let ServerMessage::First(first) = ServerMessage::decode(&reply).unwrap() else {
        panic!("refused copies")
    };
    labeled(&first.rows);
    observer
        .send(Message::Binary(copies().into()))
        .await
        .unwrap();
    let describe = Describe {
        space: consumer.app.0,
        instance: consumer.app.1,
        request_id: 9,
    }
    .encode()
    .unwrap();
    observer
        .send(Message::Binary(describe.into()))
        .await
        .unwrap();
    loop {
        let message = receive(&mut observer).await;
        let private = text
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect::<Vec<_>>();
        assert!(!message.windows(private.len()).any(|b| b == private));
        let done = Described::decode(&message).is_some();
        seen.push(message);
        if done {
            break;
        }
    }
    assert!(
        seen[2..]
            .iter()
            .any(|b| matches!(ServerMessage::decode(b), Ok(ServerMessage::Refusal(_))))
    );
    seen
}

#[tokio::test]
async fn t_ident_14_private_home() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(
        dir.path(),
        json!({"creators":{(did(&id(1))):3,(did(&id(2))):2}}),
    );
    let mut profile = server.socket(2).await;
    let stage = (id(12), create(&mut profile, &genesis(12, 2, 7)).await);
    let source = HOME.replace("note:s.note,alias:\"person\"", "alias:\"profile\"");
    let (saved, _) = save(
        &mut profile,
        stage,
        &source,
        None,
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let known: commonfabric_core_compiler::PlanLock = serde_json::from_slice(&lock).unwrap();
    let mut g = genesis(2, 2, 7);
    g.genesis.root = Some(commonfabric_core_ir::plan::LineageId(
        hex::decode(known.lineage).unwrap().try_into().unwrap(),
    ));
    g.genesis.sign(&key(2)).unwrap();
    let target = (id(2), create(&mut profile, &g).await);
    install_pattern(&mut profile, target, &source, Some(lock)).await;
    drop(profile);
    let mut owner = server.socket(1).await;
    let staging = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let (saved, _) = save(
        &mut owner,
        staging,
        HOME,
        None,
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let known: commonfabric_core_compiler::PlanLock = serde_json::from_slice(&lock).unwrap();
    let mut g = genesis(1, 1, 7);
    g.genesis.root = Some(commonfabric_core_ir::plan::LineageId(
        hex::decode(known.lineage).unwrap().try_into().unwrap(),
    ));
    g.genesis.sign(&key(1)).unwrap();
    let target = (id(1), create(&mut owner, &g).await);
    let home = install_pattern(&mut owner, target, HOME, Some(lock)).await;
    assert_eq!(
        result(&invoke(&mut owner, home.call(5, "set")).await),
        &Value::Unit
    );
    let room = (id(11), create(&mut owner, &genesis(11, 1, 7)).await);
    let consumer = install_pattern(
        &mut owner,
        room,
        &CONSUMER.replace("PERSON", &did(&id(1))),
        None,
    )
    .await;
    for n in [2, 3] {
        commit(
            &mut owner,
            room,
            n + 5,
            SpaceVerb::Grant(person(n), Role::Writer),
        )
        .await;
    }
    drop(owner);
    drop(server);
    let other = tempfile::tempdir().unwrap();
    copy_world(dir.path(), other.path());
    assert_eq!(
        private_world(dir.path(), &home, &consumer, "violet").await,
        private_world(other.path(), &home, &consumer, "purple").await
    );
}

/// A copy keeps the space's private mint, so even newly allocated identifiers
/// must agree. Each listener owns its own directory and SQLite files.
fn copy_world(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).unwrap();
    for item in fs::read_dir(src).unwrap() {
        let item = item.unwrap();
        let target = dst.join(item.file_name());
        if item.path().is_dir() {
            copy_world(&item.path(), &target)
        } else {
            fs::copy(item.path(), target).unwrap();
        }
    }
}
