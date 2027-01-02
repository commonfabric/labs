//! Live directory sessions exercise administration, sharing and scope.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[path = "support/emptied_fields.rs"]
mod emptied_fields;
#[allow(dead_code)]
#[path = "support/first_drawing.rs"]
mod first_drawing;
#[path = "support/first_view.rs"]
mod first_view;
#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[path = "support/release_cli.rs"]
mod release_cli;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;
#[path = "support/stopped.rs"]
mod stopped;

use commonfabric_core_abi::{
    administration::{Condition, LockEdit, Options},
    session::{ClientKind, Control, Open},
    source::{LockMode, SourceBundle, SourceMessage},
    space::{arguments, invitation_arguments},
};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{Delegation, DelegationId, Kind, MlDsa65Did, Scope, Target};
use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{AtomParameter, ExecutablePlan, PolicyAtom},
};
use commonfabric_core_server::directory::sharded_path;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did},
    directory::CreationPolicy,
    http::serve_directory,
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_proof,
    },
    protocol::*,
    source::other_compiler,
};

use futures_util::{SinkExt, StreamExt};
use socket::{LIMIT, Socket, key};
use std::{
    fs,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

include!("support/directory.rs");
use call::Value;
use commonfabric_core_abi::source::SaveResult;
use commonfabric_core_identity::Role as Ceiling;

const SOURCE: &str = r#"
import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type Item = {title:string; priority:Default<number,1>};
type State = {items:Default<Item[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),count:s.items.length}));
"#;

async fn save(
    s: &mut Socket,
    target: Space,
    text: &str,
    lock: Option<Vec<u8>>,
    o: Options,
) -> (SaveResult, Options) {
    let msg = SourceMessage::SavePattern {
        request_id: 4,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: if lock.is_some() {
            LockMode::Check
        } else {
            LockMode::Init
        },
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), text.into())].into(),
            lock,
        },
    };
    save_message(s, msg, o).await
}

async fn save_message(s: &mut Socket, msg: SourceMessage, o: Options) -> (SaveResult, Options) {
    let bytes = exchange(s, msg.encode_with(&o).unwrap()).await;
    let (
        SourceMessage::SavePatternResult {
            result, outcome, ..
        },
        options,
    ) = SourceMessage::decode_with(&bytes).unwrap()
    else {
        panic!()
    };
    assert_eq!(
        outcome.is_some(),
        matches!(result, SaveResult::Accepted { .. })
    );
    (result, options)
}

fn options(n: u8, condition: Condition) -> Options {
    Options {
        condition: Some(condition),
        client_event_id: Some(vec![n; 32]),
        ..Default::default()
    }
}

async fn install(s: &mut Socket, target: Space) -> (Vec<u8>, [u8; 32]) {
    let (result, o) = save(s, target, SOURCE, None, options(1, Condition::First)).await;
    let SaveResult::Accepted {
        lock, plan_hash, ..
    } = result
    else {
        panic!("{result:?} {o:?}")
    };
    assert_eq!(o.revision, Some(1));
    (lock, plan_hash)
}

#[tokio::test]
async fn conditional_save_check_and_redelivery_survive_restart() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut s = server.socket(1).await;
    let target = (id(10), create(&mut s, &genesis(10, 1, 7)).await);
    let (lock, hash) = install(&mut s, target).await;
    let text = format!("// edited\n{SOURCE}");
    let mut check = options(2, Condition::ExpectedRevision(1));
    check.check = true;
    let (_, o) = save(&mut s, target, &text, Some(lock.clone()), check).await;
    assert!(o.check);
    assert_eq!(o.report.unwrap().refusal, None);
    let (mut result, o) = save(
        &mut s,
        target,
        &text,
        Some(lock.clone()),
        options(2, Condition::ExpectedRevision(1)),
    )
    .await;
    assert!(
        matches!(result,SaveResult::Accepted{plan_hash,..} if plan_hash==hash),
        "{result:?} {o:?}"
    );
    assert_eq!(o.revision, Some(2));
    for (n, c) in [
        (3, Condition::First),
        (4, Condition::ExpectedRevision(1)),
        (6, Condition::ExpectedPlan([0; 32])),
    ] {
        let (_, o) = save(&mut s, target, SOURCE, Some(lock.clone()), options(n, c)).await;
        assert_eq!(o.revision, Some(2));
        assert_eq!(o.report.unwrap().refusal.as_deref(), Some("guard"));
    }
    drop(server);
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut s = server.socket(1).await;
    let replay = save(
        &mut s,
        target,
        "invalid source",
        None,
        options(2, Condition::ExpectedRevision(1)),
    )
    .await;
    // A replay returns the recorded installation without the notices of its
    // build.
    let SaveResult::Accepted { diagnostics, .. } = &mut result else {
        panic!("{result:?}")
    };
    assert!(!diagnostics.is_empty());
    diagnostics.clear();
    assert_eq!(replay, (result, o));
    let (_, o) = save(
        &mut s,
        target,
        SOURCE,
        Some(lock.clone()),
        options(5, Condition::ExpectedPlan(hash)),
    )
    .await;
    assert_eq!(o.report.unwrap().refusal.as_deref(), Some("guard"));
    let (_, o) = save(
        &mut s,
        target,
        SOURCE,
        Some(lock),
        options(7, Condition::ExpectedRevision(2)),
    )
    .await;
    assert_eq!(o.revision, Some(3));
    drop(server);
}

fn one(value: impl Into<Vec<u8>>) -> Vec<u8> {
    arguments(&[(1, Value::Bytes(value.into()))].into()).unwrap()
}

fn result(f: &FrameMessage) -> &Value {
    let Outcome::Receipt(o) = &f.replies[0].kind else {
        panic!("{f:?}")
    };
    let Disposition::Committed {
        result: Shown::Value(v),
        ..
    } = &o.disposition
    else {
        panic!("{o:?}")
    };
    v
}

/// Reads at most `count` rows of a view after the row `after`.
async fn page(
    s: &mut Socket,
    target: Space,
    view: u32,
    after: Option<[u8; 32]>,
    count: u32,
) -> Result<FirstMessage, Refusal> {
    let ClientMessage::Subscribe(mut m) =
        ClientMessage::decode(&subscription(target.0, target.1, view)).unwrap()
    else {
        panic!()
    };
    let cursor = after.map(Vec::from).unwrap_or_default();
    m.window = ViewWindow { cursor, count };
    let options = ReadOptions {
        once: true,
        ..Default::default()
    };
    let bytes = m.encode_scoped(&options, None).unwrap();
    match ServerMessage::decode(&exchange(s, bytes).await).unwrap() {
        ServerMessage::First(first) => Ok(first),
        ServerMessage::Refusal(refused) => Err(refused.reason),
        other => panic!("{other:?}"),
    }
}

async fn read(
    s: &mut Socket,
    target: Space,
    view: u32,
    parameters: Vec<u8>,
    branch: Option<u64>,
) -> ServerMessage {
    ServerMessage::decode(&read_bytes(s, target, view, parameters, branch).await).unwrap()
}

async fn read_bytes(
    s: &mut Socket,
    target: Space,
    view: u32,
    parameters: Vec<u8>,
    branch: Option<u64>,
) -> Vec<u8> {
    let ClientMessage::Subscribe(mut m) =
        ClientMessage::decode(&subscription(target.0, target.1, view)).unwrap()
    else {
        panic!()
    };
    m.parameters = parameters;
    let bytes = m
        .encode_scoped(
            &ReadOptions {
                once: true,
                ..Default::default()
            },
            branch,
        )
        .unwrap();
    exchange(s, bytes).await
}

fn preview_parameters(id: impl Into<Vec<u8>>, secret: Option<[u8; 32]>) -> Vec<u8> {
    let mut parameters = one(id);
    parameters.drain(4..8);
    if let Some(secret) = secret {
        parameters[..4].copy_from_slice(&2u32.to_le_bytes());
        parameters.extend_from_slice(&one(secret)[8..]);
    }
    parameters
}

// A fresh socket puts every refusal at the same sequence number (T-SHARE-4).
async fn refused_preview(
    server: &Server,
    target: Space,
    id: [u8; 16],
    secret: Option<[u8; 32]>,
) -> Vec<u8> {
    let parameters = preview_parameters(id, secret);
    let mut outsider = server.connect(5).await;
    let bytes = read_bytes(&mut outsider, target, 5, parameters, None).await;
    assert!(matches!(
        ServerMessage::decode(&bytes),
        Ok(ServerMessage::Refusal(_))
    ));
    bytes
}

#[tokio::test]
async fn t_space_12_native_client_requires_confirmation_and_records_membership_across_restart() {
    use commonfabric_core_client::{Client, Credentials, Journal, Surface, parse_lenient};
    use commonfabric_core_store::binding::Store;
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (owner, target) = setup(&server).await;
    drop(owner);
    let journal = dir.path().join("journal");
    let mut client = Client::connect(
        &format!("ws://{}", server.addr),
        Arc::new(Credentials {
            signer: key(1),
            chain: vec![],
            scope: None,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(journal.clone()),
        None,
    )
    .await
    .unwrap();
    let verb = |name: &str| {
        parse_lenient(
            &format!("cf://{}/{}/~space/{name}", server.addr, did(&target.0)),
            None,
        )
        .unwrap()
    };
    let grant = json!({"subject":hex::encode(id(3)), "role":Role::Reader as u8});
    let revoke = json!({"subject":hex::encode(id(3))});
    let declined = client
        .call_reviewed(
            &verb("grant"),
            grant.clone(),
            [1; 32],
            Surface::Native,
            &mut |terms| {
                assert_eq!(
                    terms["arguments"],
                    json!({"subject":did(&id(3)),"role":"reader"})
                );
                Ok(false)
            },
        )
        .await
        .unwrap_err();
    assert!(declined.to_string().contains("evidence"));
    assert!(
        client
            .call_reviewed(
                &verb("leave"),
                json!({}),
                [1; 32],
                Surface::Native,
                &mut |_| panic!("Unexpected review")
            )
            .await
            .is_err()
    );
    assert!(!journal.exists());
    for (name, args, n) in [("grant", grant, 2), ("revoke", revoke, 3)] {
        let mut confirmed = false;
        let reply = client
            .call_reviewed(&verb(name), args, [n; 32], Surface::Native, &mut |terms| {
                assert_eq!(terms["principal"], did(&id(1)));
                assert_eq!(terms["verb"], name);
                assert_eq!(terms["arguments"]["subject"], did(&id(3)));
                assert!(terms["expires_at_ms"].as_u64().unwrap() > now());
                confirmed = true;
                Ok(true)
            })
            .await
            .unwrap();
        assert!(confirmed);
        assert_eq!(reply.json["status"], "committed", "{:?}", reply.json);
    }
    drop(client);
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    subscribe(&mut owner, target, 4).await;
    let path = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    assert_eq!(installed::position(&path), 2);
    server.stop().await;
    let space = core::SpaceInstance::open(Store::open(path).unwrap(), true).unwrap();
    let changes = space.changes(PrincipalId(id(1))).unwrap();
    assert_eq!(changes.len(), 3);
    for (change, cause) in changes[1..]
        .iter()
        .zip([core::ChangeCause::Grant, core::ChangeCause::Revoke])
    {
        assert_eq!(change.subject, person(3));
        assert_eq!(change.cause, cause);
        assert_eq!(change.surface, Some(Surface::Native));
        assert!(change.evidence_digest.is_some());
    }
}

#[tokio::test]
async fn t_space_9_even_an_empty_space_needs_evidence_to_delete() {
    use commonfabric_core_client::{
        Client, ClientError, Credentials, Journal, Surface, parse_lenient,
    };
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let delete = |n, evidence| event(target, n, SpaceVerbId::Delete, one(target.0), evidence);
    let evidence = |f: FrameMessage| {
        matches!(&f.outcomes[0].kind, Outcome::Refused { reason } | Outcome::Rejected { reason }
            if reason.class() == ReasonClass::Evidence)
    };
    assert!(evidence(invoke(&mut owner, delete(29, None)).await));
    // Another owner reads the space.
    commit(
        &mut owner,
        target,
        30,
        SpaceVerb::Grant(person(2), Role::Owner),
    )
    .await;
    assert!(evidence(invoke(&mut owner, delete(31, None)).await));
    commit(&mut owner, target, 32, SpaceVerb::Revoke(person(2))).await;
    // Evidence that does not decode is not the absence of evidence.
    assert!(evidence(
        invoke(&mut owner, delete(36, Some(vec![1, 2, 3]))).await
    ));
    drop(owner);
    let bound = Scope {
        spaces: commonfabric_core_identity::Covered::Only(vec![did(&target.0).parse().unwrap()]),
        ..Scope::ALL
    };
    let (mut scoped, _) = server
        .scoped(1, vec![], Some(bound.encode().unwrap()))
        .await;
    assert!(evidence(invoke(&mut scoped, delete(50, None)).await));
    drop(scoped);
    let start = now() / 1000 * 1000;
    for (n, kind) in [(37, Kind::Represents), (38, Kind::ActsFor)] {
        let link = Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            kind,
            Scope::ALL,
            start,
            Some(start + 55000),
        )
        .unwrap();
        let (mut device, _) = server.open(2, vec![link.encode().unwrap()]).await;
        assert!(evidence(invoke(&mut device, delete(n, None)).await));
    }
    let origin = format!("ws://{}", server.addr);
    let connect = |scope| {
        Client::connect(
            &origin,
            Arc::new(Credentials {
                signer: key(1),
                chain: vec![],
                scope,
                deployment: Some(key(99).did().clone()),
            }),
            Journal(dir.path().join("journal")),
            None,
        )
    };
    let base = format!("cf://{}/{}", server.addr, did(&target.0));
    let space = parse_lenient(&base, None).unwrap();
    let outcome = |reply: serde_json::Value| (reply["status"].clone(), reply["class"].clone());
    let committed = (json!("committed"), serde_json::Value::Null);
    let kept = (json!("refused"), json!("guard"));
    let mut client = connect(None).await.unwrap();
    let verb = |name: &str| parse_lenient(&format!("{base}/~space/{name}"), None).unwrap();
    // An open invitation lets its addressee read the space's preview.
    let invite = json!({
        "id": hex::encode([7; 16]),
        "role": Role::Reader as u8,
        "expiresAtMs": now() + 50000,
        "uses": 1,
        "note": "",
        "addressee": hex::encode(id(3)),
    });
    let reply = client
        .call_reviewed(
            &verb("invite"),
            invite,
            [60; 32],
            Surface::Native,
            &mut |_| Ok(true),
        )
        .await
        .unwrap();
    assert_eq!(outcome(reply.json), committed);
    let reply = client
        .delete_unshared(&space, [61; 32], &mut |_| Ok(true))
        .await
        .unwrap();
    assert_eq!(outcome(reply.json), kept);
    let withdraw = json!({"id": hex::encode([7; 16])});
    let reply = client
        .call(&verb("withdraw"), withdraw, [62; 32], &mut |_| Ok(false))
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    for (n, subject, role) in [
        (1, hex::encode(id(3)), Role::Reader),
        (3, String::new(), Role::Reader),
        (5, hex::encode(id(3)), Role::Sender),
    ] {
        let grant = json!({"subject": subject, "role": role as u8});
        let reply = client
            .call_reviewed(&verb("grant"), grant, [n; 32], Surface::Native, &mut |_| {
                Ok(true)
            })
            .await
            .unwrap();
        assert_eq!(outcome(reply.json), committed);
        let reply = client
            .delete_unshared(&space, [n + 10; 32], &mut |_| Ok(true))
            .await
            .unwrap();
        assert_eq!(outcome(reply.json), kept);
        let revoke = json!({"subject": subject});
        let reply = client
            .call_reviewed(
                &verb("revoke"),
                revoke,
                [n + 1; 32],
                Surface::Native,
                &mut |_| Ok(true),
            )
            .await
            .unwrap();
        assert_eq!(outcome(reply.json), committed);
    }
    let reply = client
        .delete_unshared(&space, [20; 32], &mut |_| Ok(true))
        .await
        .unwrap();
    assert_eq!(outcome(reply.json), committed);
    let gone = client.read(&verb("me"), Default::default()).await;
    let gone = ClientError::classify(gone.unwrap_err());
    assert!(matches!(gone, ClientError::NotFound(_)), "{gone:?}");
    drop(client);
    server.stop().await;
}

#[tokio::test]
async fn an_agent_creates_with_owner_scope_and_uses_invitations_for_its_person() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let start = now() / 1000 * 1000;
    let open = |scope| {
        let link = Delegation::issue(
            &key(1),
            key(4).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            scope,
            start,
            Some(start + 55000),
        )
        .unwrap();
        server.open(4, vec![link.encode().unwrap()])
    };
    let second = genesis(11, 1, 8);
    for scope in [
        Scope {
            role: Ceiling::Writer,
            ..Scope::ALL
        },
        Scope {
            spaces: commonfabric_core_identity::Covered::Only(vec![key(11).did().clone()]),
            ..Scope::ALL
        },
    ] {
        let (mut limited, _) = open(scope).await;
        let bytes = exchange(&mut limited, second.encode().unwrap()).await;
        assert!(matches!(
            Created::decode(&bytes).unwrap().result,
            CreateResult::Refused
        ));
    }
    let (mut agent, _) = open(Scope::ALL).await;
    let board = (id(11), create(&mut agent, &second).await);
    let issue = |n: u8, guest| {
        SpaceVerb::Invite(core::Invite {
            id: [n; 16],
            role: Role::Reader,
            addressee: Some(PrincipalId(id(guest))),
            max_uses: 1,
            expires_at_ms: now() as i64 + 50000,
            note: "Join",
            space_name: None,
            inviter_name: None,
            secret: None,
        })
    };
    let gift = issue(7, 3);
    let challenge = nonce(&mut owner, board.0, gift.id()).await;
    let proof = evidence(1, board.0, gift.id(), &gift.arguments(), challenge);
    let invitation = event(
        board,
        1,
        gift.id(),
        invitation_arguments(gift).unwrap(),
        Some(proof),
    );
    assert_eq!(result(&invoke(&mut owner, invitation).await), &Value::Unit);
    let withdraw = event(board, 2, SpaceVerbId::Withdraw, one([7; 16]), None);
    assert_eq!(result(&invoke(&mut agent, withdraw).await), &Value::Unit);

    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(3), Role::Owner),
    )
    .await;
    commit(&mut owner, target, 4, SpaceVerb::Leave).await;
    let mut other = server.connect(3).await;
    let gift = issue(8, 1);
    let challenge = nonce(&mut other, target.0, gift.id()).await;
    let proof = evidence(3, target.0, gift.id(), &gift.arguments(), challenge);
    let invitation = event(
        target,
        5,
        gift.id(),
        invitation_arguments(gift).unwrap(),
        Some(proof),
    );
    assert_eq!(result(&invoke(&mut other, invitation).await), &Value::Unit);
    let join = event(target, 6, SpaceVerbId::Redeem, one([8; 16]), None);
    assert!(matches!(
        result(&invoke(&mut agent, join).await),
        Value::Record(_)
    ));
    server.stop().await;
}

#[tokio::test]
async fn home_names_the_lifetime_limit_for_each_kind_of_delegation() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, 7)).await);
    let start = now() / 1000 * 1000;
    for (n, kind, value) in [(2, Kind::ActsFor, 60_000), (3, Kind::Represents, 120_000)] {
        let link = Delegation::issue(
            &key(1),
            key(n).did().clone(),
            Some(key(99).did().clone()),
            kind,
            Scope::ALL,
            start,
            Some(start + value + 1),
        )
        .unwrap();
        let request = event(
            home,
            n,
            SpaceVerbId::RecordDelegation,
            one(link.encode().unwrap()),
            None,
        );
        let reply = invoke(&mut owner, request.clone()).await;
        let expected = call::ReceivedReason::detailed(call::Detail::Limit {
            limit: call::Limit::DelegationLifetimeMs,
            value,
        });
        assert!(
            matches!(&reply.outcomes[0].kind, Outcome::Refused { reason } if *reason == expected),
            "{reply:?}"
        );
        let repeat = invoke(&mut owner, request).await;
        assert!(
            matches!(&repeat.replies[0].kind, Outcome::Receipt(receipt)
                if matches!(&receipt.disposition, call::Disposition::Refused { reason }
                    if reason.class() == ReasonClass::Budget && reason.detail().is_none())),
            "{repeat:?}"
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn an_agent_can_record_what_its_principal_signed() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, 7)).await);
    let start = now() / 1000 * 1000;
    let link = |n| {
        Delegation::issue(
            &key(1),
            key(n).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            start,
            Some(start + 55000),
        )
        .unwrap()
    };
    let (mut agent, _) = server.open(4, vec![link(4).encode().unwrap()]).await;
    let signed = link(5);
    let mut corrupt = signed.encode().unwrap();
    *corrupt.last_mut().unwrap() ^= 1;
    let invalid = event(home, 3, SpaceVerbId::RecordDelegation, one(corrupt), None);
    assert!(!matches!(
        invoke(&mut agent, invalid).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    let record = event(
        home,
        1,
        SpaceVerbId::RecordDelegation,
        one(signed.encode().unwrap()),
        None,
    );
    assert_eq!(result(&invoke(&mut agent, record).await), &Value::Unit);
    let revoke = commonfabric_core_identity::Revocation::sign(
        &key(1),
        key(1).did().clone(),
        Target::Id(signed.id),
    )
    .unwrap();
    let event = event(
        home,
        2,
        SpaceVerbId::RevokeDelegation,
        one(revoke.encode().unwrap()),
        None,
    );
    assert_eq!(result(&invoke(&mut agent, event).await), &Value::Unit);
    server.stop().await;
}

#[tokio::test]
async fn an_agent_delivers_a_release_only_with_a_live_signing_chain() {
    use self::core::following::Verb;
    use commonfabric_core_identity::releases::{Action, PublicationStatement, Statement};

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, source) = setup(&server).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, 7)).await);
    let (lock, plan) = install(&mut owner, source).await;
    let lineage = commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap())
        .unwrap()
        .lineage;
    let start = now() / 1000 * 1000;
    let link = |n, kind| {
        Delegation::issue(
            &key(1),
            key(n).did().clone(),
            Some(key(99).did().clone()),
            kind,
            Scope::ALL,
            start,
            Some(start + 55000),
        )
        .unwrap()
    };
    let (mut agent, _) = server
        .open(4, vec![link(4, Kind::ActsFor).encode().unwrap()])
        .await;
    let revoked = link(5, Kind::Represents);
    let revoke = commonfabric_core_identity::Revocation::sign(
        &key(1),
        key(1).did().clone(),
        Target::Id(revoked.id),
    )
    .unwrap();
    let record = event(
        home,
        2,
        SpaceVerbId::RevokeDelegation,
        one(revoke.encode().unwrap()),
        None,
    );
    assert_eq!(result(&invoke(&mut owner, record).await), &Value::Unit);

    let publish = |device, delegation| {
        let statement = Statement::Publication(PublicationStatement {
            publisher: key(1).did().clone(),
            source_space: MlDsa65Did::from_digest(source.0),
            lineage: hex::decode(&lineage).unwrap().try_into().unwrap(),
            number: 1,
            previous: None,
            chain: vec![delegation],
            action: Action::Release {
                plan,
                subplans: vec![],
                lock: content_hash(&lock),
                bundle: None,
                revision: 1,
                base: 0,
                issued_at_ms: start,
            },
        })
        .sign(&key(device))
        .unwrap();
        let args = arguments(
            &[
                (1, Value::Bytes(statement.encode().unwrap())),
                (2, Value::Enum(0)),
            ]
            .into(),
        )
        .unwrap();
        EventMessage {
            handler: Verb::Publish as u32,
            ..event(source, device, SpaceVerbId::Leave, args, None)
        }
    };
    let refusal = invoke(&mut agent, publish(5, revoked)).await;
    assert!(
        matches!(&refusal.outcomes[0].kind, Outcome::Refused { reason } if reason.class() == ReasonClass::Guard)
    );
    let accepted = invoke(&mut agent, publish(6, link(6, Kind::Represents))).await;
    assert_eq!(result(&accepted), &Value::Unit);
    server.stop().await;
}

#[tokio::test]
async fn a_delegated_guest_can_join_and_leave_only_within_scope() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let invitation = [7; 16];
    let gift = SpaceVerb::Invite(core::Invite {
        id: invitation,
        role: Role::Reader,
        addressee: Some(PrincipalId(id(3))),
        max_uses: 1,
        expires_at_ms: now() as i64 + 50000,
        note: "Join",
        space_name: None,
        inviter_name: None,
        secret: None,
    });
    let challenge = nonce(&mut owner, target.0, gift.id()).await;
    let proof = evidence(1, target.0, gift.id(), &gift.arguments(), challenge);
    let issue = event(
        target,
        1,
        gift.id(),
        invitation_arguments(gift).unwrap(),
        Some(proof),
    );
    assert_eq!(result(&invoke(&mut owner, issue).await), &Value::Unit);
    for (n, scope) in [
        (
            4,
            Scope {
                spaces: commonfabric_core_identity::Covered::Only(vec![key(3).did().clone()]),
                ..Scope::ALL
            },
        ),
        (
            5,
            Scope {
                role: Ceiling::Reader,
                ..Scope::ALL
            },
        ),
    ] {
        let start = now() / 1000 * 1000;
        let link = Delegation::issue(
            &key(3),
            key(n).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            scope,
            start,
            Some(start + 55000),
        )
        .unwrap();
        let (mut device, control) = server.open(n, vec![link.encode().unwrap()]).await;
        assert!(matches!(control, Control::Welcome { .. }));
        let join = event(target, n, SpaceVerbId::Redeem, one(invitation), None);
        let outcome = invoke(&mut device, join).await;
        if n == 4 {
            assert!(matches!(outcome.outcomes[0].kind, Outcome::Refused { .. }));
            continue;
        }
        assert!(matches!(result(&outcome), Value::Record(_)));
        let leave = event(
            target,
            6,
            SpaceVerbId::Leave,
            SpaceVerb::Leave.arguments(),
            None,
        );
        assert_eq!(result(&invoke(&mut device, leave).await), &Value::Unit);
    }
    server.stop().await;
}

#[tokio::test]
async fn reviewed_invitation_preview_redemption_withdrawal_and_revocation() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let mut guest = server.connect(3).await;
    let invitation = [7; 16];
    let gift = SpaceVerb::Invite(core::Invite {
        id: invitation,
        role: Role::Reader,
        addressee: Some(PrincipalId(id(3))),
        max_uses: 1,
        expires_at_ms: now() as i64 + 50000,
        note: "Join",
        space_name: Some("Café"),
        inviter_name: Some("Renée"),
        secret: None,
    });
    let challenge = nonce(&mut owner, target.0, gift.id()).await;
    let SpaceVerb::Invite(terms) = gift else {
        unreachable!()
    };
    let expired = SpaceVerb::Invite(core::Invite {
        expires_at_ms: 1,
        ..terms
    });
    let bad_proof = evidence(1, target.0, gift.id(), &expired.arguments(), challenge);
    let bad_issue = event(
        target,
        8,
        gift.id(),
        invitation_arguments(expired).unwrap(),
        Some(bad_proof),
    );
    assert!(matches!(
        invoke(&mut owner, bad_issue).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    let proof = evidence(1, target.0, gift.id(), &gift.arguments(), challenge);
    let mut issue = event(
        target,
        1,
        gift.id(),
        invitation_arguments(gift).unwrap(),
        Some(proof),
    );
    assert_eq!(
        result(&invoke(&mut owner, issue.clone()).await),
        &Value::Unit
    );
    issue.client_event_id = vec![9; 32];
    assert!(matches!(
        invoke(&mut owner, issue).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    let mut preview = one(invitation);
    preview.drain(4..8);
    let ServerMessage::First(first) = read(&mut guest, target, 5, preview, None).await else {
        panic!("Expected a preview")
    };
    for bytes in [id(1).as_slice(), "Café".as_bytes(), "Renée".as_bytes()] {
        assert!(first.rows.windows(bytes.len()).any(|part| part == bytes));
    }
    let expected = refused_preview(&server, (id(44), target.1), invitation, None).await;
    for id in [[8; 16], invitation] {
        assert_eq!(refused_preview(&server, target, id, None).await, expected);
    }
    let join = event(target, 2, SpaceVerbId::Redeem, one(invitation), None);
    let mut missing = join.clone();
    missing.space = id(44).to_vec();
    let mut wrong = join.clone();
    wrong.arguments = one([8; 16]);
    let miss = exchange(&mut guest, ClientMessage::Event(missing).encode().unwrap()).await;
    let bad = exchange(&mut guest, ClientMessage::Event(wrong).encode().unwrap()).await;
    assert_eq!(&miss[18..], &bad[18..]);
    assert!(matches!(
        result(&invoke(&mut guest, join).await),
        Value::Record(_)
    ));
    assert!(matches!(
        read(&mut guest, target, 2, vec![], None).await,
        ServerMessage::First(_)
    ));
    for view in [6, 7] {
        assert!(matches!(
            read(&mut owner, target, view, vec![], None).await,
            ServerMessage::First(_)
        ));
        assert!(matches!(
            read(&mut guest, target, view, vec![], None).await,
            ServerMessage::Refusal(_)
        ));
    }
    let secret = [88; 32];
    let by_secret = SpaceVerb::Invite(core::Invite {
        id: [12; 16],
        role: Role::Owner,
        addressee: None,
        secret: Some(&secret),
        ..terms
    });
    let unauthorized = event(
        target,
        9,
        by_secret.id(),
        invitation_arguments(by_secret).unwrap(),
        None,
    );
    assert!(matches!(
        &invoke(&mut guest, unauthorized).await.outcomes[0].kind,
        Outcome::Refused { reason } if reason.class() == ReasonClass::Role(Role::Owner)
    ));
    let challenge = nonce(&mut owner, target.0, by_secret.id()).await;
    let proof = evidence(
        1,
        target.0,
        by_secret.id(),
        &by_secret.arguments(),
        challenge,
    );
    let issue = event(
        target,
        10,
        by_secret.id(),
        invitation_arguments(by_secret).unwrap(),
        Some(proof),
    );
    assert_eq!(result(&invoke(&mut owner, issue).await), &Value::Unit);
    assert_eq!(
        refused_preview(&server, target, [12; 16], Some([42; 32])).await,
        expected
    );
    // Only the one-shot invitation view can find the instance before membership.
    let ClientMessage::Subscribe(mut preview) =
        ClientMessage::decode(&subscription(target.0, target.1, 5)).unwrap()
    else {
        unreachable!()
    };
    preview.instance.clear();
    preview.parameters = preview_parameters([12; 16], Some(secret));
    let once = ReadOptions {
        once: true,
        ..Default::default()
    };
    let mut stranger = server.connect(4).await;
    let response = exchange(&mut stranger, preview.encode_read(&once).unwrap()).await;
    let ServerMessage::First(first) = ServerMessage::decode(&response).unwrap() else {
        panic!("Expected a preview without an instance")
    };
    assert_eq!(&first.dictionaries.identifiers[4..36], &target.1);
    let mut invalid = preview.clone();
    invalid.parameters = preview_parameters([12; 16], Some([42; 32]));
    for request in [
        invalid.encode_read(&once).unwrap(),
        preview.encode_read(&ReadOptions::default()).unwrap(),
    ] {
        let mut outsider = server.connect(5).await;
        assert_eq!(exchange(&mut outsider, request).await, expected);
    }
    for offered in [None, Some([42; 32])] {
        let args = invitation_arguments(SpaceVerb::Redeem(
            [12; 16],
            offered.as_ref().map(|a| a.as_slice()),
        ))
        .unwrap();
        let invalid = event(target, 2, SpaceVerbId::Redeem, args, None);
        let bytes = exchange(
            &mut stranger,
            ClientMessage::Event(invalid).encode().unwrap(),
        )
        .await;
        assert_eq!(&miss[18..], &bytes[18..]);
    }
    let args = invitation_arguments(SpaceVerb::Redeem([12; 16], Some(&secret))).unwrap();
    let joined = invoke(
        &mut stranger,
        event(target, 11, SpaceVerbId::Redeem, args, None),
    )
    .await;
    let Value::Record(fields) = result(&joined) else {
        panic!("Expected a redemption receipt")
    };
    assert_eq!(fields.get(&1), Some(&Value::Enum(Role::Owner as u32)));
    assert_eq!(
        refused_preview(&server, target, [12; 16], Some(secret)).await,
        expected
    );
    let spare = SpaceVerb::Invite(core::Invite {
        id: [13; 16],
        role: Role::Owner,
        addressee: Some(PrincipalId(id(5))),
        ..terms
    });
    let challenge = nonce(&mut owner, target.0, spare.id()).await;
    let proof = evidence(1, target.0, spare.id(), &spare.arguments(), challenge);
    let issue = event(
        target,
        12,
        spare.id(),
        invitation_arguments(spare).unwrap(),
        Some(proof),
    );
    assert_eq!(result(&invoke(&mut owner, issue).await), &Value::Unit);
    let withdraw = event(target, 3, SpaceVerbId::Withdraw, one([13; 16]), None);
    assert_eq!(result(&invoke(&mut stranger, withdraw).await), &Value::Unit);
    assert_eq!(
        refused_preview(&server, target, [13; 16], None).await,
        expected
    );
    commit(&mut owner, target, 4, SpaceVerb::Revoke(person(3))).await;
    assert!(matches!(
        read(&mut guest, target, 2, vec![], None).await,
        ServerMessage::Refusal(_)
    ));
    server.stop().await;
}

/// READ-21. A page begins after the last row of the page before it. If that row
/// was removed since, the server refuses the page, and does not answer that the
/// list has ended. The reader goes on after an earlier row.
#[tokio::test]
async fn a_page_after_a_removed_row_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    for n in 2..6 {
        let grant = SpaceVerb::Grant(person(n), Role::Reader);
        commit(&mut owner, target, 40 + n, grant).await;
    }
    // Reads one member at a time, and notes who it is.
    let who = |rows: &[u8]| {
        let mut people = 1..6;
        people.find(|&n| contains_value(rows, Value::Bytes(id(n).to_vec())))
    };
    let mut listed: Vec<([u8; 32], u8)> = vec![];
    loop {
        let after = listed.last().map(|(row, _)| *row);
        let first = page(&mut owner, target, 3, after, 1).await.unwrap();
        listed.push((ids(&first.rows)[0], who(&first.rows).unwrap()));
        if first.dictionaries.identifiers.last() == Some(&0) {
            break;
        }
    }
    assert_eq!(listed.len(), 5);

    // A member other than the owner leaves after the page with their row.
    let at = (1..4).find(|&at| listed[at].1 != 1).unwrap();
    let revoke = SpaceVerb::Revoke(person(listed[at].1));
    commit(&mut owner, target, 50, revoke).await;
    let refused = page(&mut owner, target, 3, Some(listed[at].0), 9).await;
    assert_eq!(refused.unwrap_err(), Refusal::NotFound);
    let rest = page(&mut owner, target, 3, Some(listed[at - 1].0), 9).await;
    let mut expected: Vec<_> = listed[at + 1..].iter().map(|(row, _)| *row).collect();
    expected.sort();
    assert_eq!(ids(&rest.unwrap().rows), expected);
    server.stop().await;
}

/// READ-21. A change of a role moves nobody in the list, so a reader who goes
/// through its pages meanwhile meets each member once.
#[tokio::test]
async fn a_member_keeps_their_place_when_their_role_changes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    for n in 2..8 {
        let grant = SpaceVerb::Grant(person(n), Role::Reader);
        commit(&mut owner, target, 40 + n, grant).await;
    }
    let who = |rows: &[u8]| {
        let mut people = 1..8;
        people.find(|&n| contains_value(rows, Value::Bytes(id(n).to_vec())))
    };
    let mut listed: Vec<([u8; 32], u8)> = vec![];
    let everybody = loop {
        let after = listed.last().map(|(row, _)| *row);
        let first = page(&mut owner, target, 3, after, 1).await.unwrap();
        listed.push((ids(&first.rows)[0], who(&first.rows).unwrap()));
        if first.dictionaries.identifiers.last() == Some(&0) {
            break listed.iter().map(|(_, n)| *n).collect::<Vec<_>>();
        }
        // The roles of the member just read and of one further on change.
        if listed.len() == 3 {
            let next = listed[2].1;
            let unread = (2..8).filter(|n| listed.iter().all(|(_, read)| read != n));
            for n in unread.take(1).chain([next]).filter(|&n| n != 1) {
                let grant = SpaceVerb::Grant(person(n), Role::Writer);
                commit(&mut owner, target, 60 + n, grant).await;
            }
        }
    };
    let mut expected: Vec<_> = (1..8).map(|n| (id(n), n)).collect();
    expected.sort();
    let expected: Vec<_> = expected.into_iter().map(|(_, n)| n).collect();
    assert_eq!(everybody, expected);
    server.stop().await;
}

#[tokio::test]
async fn administration_branch_and_owner_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let (lock, _) = install(&mut owner, target).await;
    let lineage = commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap())
        .unwrap()
        .lineage;
    let lineage = hex::decode(&lineage).unwrap();
    let create = arguments(
        &[
            (1, Value::Bytes(lineage.to_vec())),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    let instance = result(
        &invoke(
            &mut owner,
            event(target, 2, SpaceVerbId::Instantiate, create, None),
        )
        .await,
    )
    .clone();
    let Value::Bytes(instance) = instance else {
        panic!()
    };
    let branch = invoke(
        &mut owner,
        event(
            target,
            3,
            SpaceVerbId::Branch,
            one(2u64.to_le_bytes()),
            None,
        ),
    )
    .await;
    let Value::Bytes(b) = result(&branch) else {
        panic!()
    };
    let branch_id = u64::from_le_bytes(b.as_slice().try_into().unwrap());
    let scoped =
        |frame| commonfabric_core_abi::administration::on_branch(frame, branch_id).unwrap();
    let describe = Describe {
        request_id: 7,
        space: target.0,
        instance: instance.as_slice().try_into().unwrap(),
    }
    .encode()
    .unwrap();
    assert!(Described::decode(&exchange(&mut owner, scoped(describe.clone())).await).is_some());
    let resolve = Resolve {
        request_id: 8,
        address: format!("cf://{}/{}/~space", server.1, did(&target.0)),
    }
    .encode()
    .unwrap();
    assert!(matches!(
        ResolvedMessage::decode(&exchange(&mut owner, scoped(resolve)).await)
            .unwrap()
            .result,
        Resolved::Found { .. }
    ));
    for view in 8..=11 {
        assert!(matches!(
            read(&mut owner, target, view, vec![], None).await,
            ServerMessage::First(_)
        ));
    }
    let sub = ClientMessage::decode(&subscription(target.0, target.1, 11)).unwrap();
    let first = exchange(&mut owner, sub.encode_scoped(Some(branch_id)).unwrap()).await;
    assert!(matches!(
        ServerMessage::decode(&first),
        Ok(ServerMessage::First(_))
    ));
    let remove = ClientMessage::Event(event(
        target,
        4,
        SpaceVerbId::Remove,
        one(instance.clone()),
        None,
    ));
    let reply = exchange(&mut owner, remove.encode_scoped(Some(branch_id)).unwrap()).await;
    let (frame, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert_eq!(result(&frame), &Value::Unit);
    assert_eq!(frame.deltas.len(), 1);
    owner
        .send(Message::Binary(
            ClientMessage::Unsubscribe(UnsubscribeMessage { sub_id: 11 })
                .encode()
                .unwrap()
                .into(),
        ))
        .await
        .unwrap();
    let ServerMessage::First(main) = read(&mut owner, target, 9, vec![], None).await else {
        panic!()
    };
    assert!(main.rows.windows(32).any(|v| v == instance));
    let ServerMessage::First(private) = read(&mut owner, target, 9, vec![], Some(branch_id)).await
    else {
        panic!()
    };
    assert!(!private.rows.windows(32).any(|v| v == instance));
    assert!(Described::decode(&exchange(&mut owner, scoped(describe)).await).is_none());
    let mut o = options(5, Condition::ExpectedRevision(1));
    o.branch = Some(branch_id);
    let (_, reply) = save(&mut owner, target, SOURCE, Some(lock.clone()), o).await;
    assert_eq!(reply.revision, Some(2));
    let mut check = options(7, Condition::ExpectedRevision(2));
    check.branch = Some(branch_id);
    check.check = true;
    let (_, o) = save(&mut owner, target, SOURCE, Some(lock), check).await;
    assert_eq!(o.report.unwrap().refusal, None);
    let merge = event(
        target,
        8,
        SpaceVerbId::Merge,
        one(branch_id.to_le_bytes()),
        None,
    );
    let merged = invoke(&mut owner, merge).await;
    assert_merge(result(&merged), &[None, None]);
    let args = one(2u64.to_le_bytes());
    let invalid = one(u64::MAX.to_le_bytes());
    let denied = event(target, 12, SpaceVerbId::Recover, invalid, None);
    assert!(matches!(
        invoke(&mut owner, denied).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    let recover = event(target, 6, SpaceVerbId::Recover, args, None);
    let recovered = invoke(&mut owner, recover.clone()).await;
    let Value::Record(fields) = result(&recovered) else {
        panic!("Expected a recovery receipt")
    };
    assert!(matches!(fields[&1], Value::Bytes(_)));
    assert_eq!(fields[&2], Value::Int(0));
    assert_eq!(fields[&3], Value::Int(0));
    assert_eq!(fields[&4], Value::Array(vec![]));
    assert_eq!(fields[&5], Value::Bytes(2u64.to_le_bytes().to_vec()));
    assert_eq!(
        recovered.replies,
        invoke(&mut owner, recover.clone()).await.replies
    );
    drop(server);
}

#[tokio::test]
async fn authority_is_rechecked_for_every_directory_request() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let home = (id(1), create(&mut owner, &genesis(1, 1, 7)).await);
    for kind in [Kind::Represents, Kind::ActsFor] {
        let start = now() / 1000 * 1000;
        let link = Delegation::issue(
            &key(1),
            key(2).did().clone(),
            Some(key(99).did().clone()),
            kind,
            Scope::ALL,
            start,
            Some(start + 55000),
        )
        .unwrap();
        let (mut device, control) = server.open(2, vec![link.encode().unwrap()]).await;
        assert!(matches!(control, Control::Welcome { .. }));
        subscribe(&mut device, target, 1).await;
        if kind == Kind::ActsFor {
            assert!(matches!(
                ServerMessage::decode(
                    &exchange(&mut device, review(target.0, SpaceVerbId::Invite)).await
                ),
                Ok(ServerMessage::Refusal(_))
            ));
            let invite = event(target, 1, SpaceVerbId::Invite, vec![], None);
            assert!(!matches!(
                invoke(&mut device, invite).await.outcomes[0].kind,
                Outcome::Committed { .. }
            ));
        }
        if kind == Kind::ActsFor {
            let redeem = event(target, 23, SpaceVerbId::Redeem, one([2; 16]), None);
            assert!(matches!(
                invoke(&mut device, redeem).await.outcomes[0].kind,
                Outcome::Refused { .. }
            ));
            install(&mut device, target).await;
            let data = sharded_path(&dir.path().join("directory/data"), target.0);
            assert!(
                !fs::read_dir(data)
                    .unwrap()
                    .flatten()
                    .any(|e| e.path().extension().is_some_and(|v| v == "provenance"))
            );
        }
        let revoke = commonfabric_core_identity::Revocation::sign(
            &key(1),
            key(1).did().clone(),
            Target::Id(link.id),
        )
        .unwrap();
        let revoke = event(
            home,
            10 + kind as u8,
            SpaceVerbId::RevokeDelegation,
            one(revoke.encode().unwrap()),
            None,
        );
        assert_eq!(result(&invoke(&mut owner, revoke).await), &Value::Unit);
        assert!(matches!(
            Control::decode(&receive(&mut device).await),
            Some(Control::Closing {
                reason: commonfabric_core_abi::session::Closing::Authority,
                ..
            })
        ));
    }
    for scope in [
        Scope {
            role: Ceiling::Reader,
            ..Scope::ALL
        },
        Scope {
            reads: Some(vec![]),
            ..Scope::ALL
        },
    ] {
        let (mut s, control) = server
            .scoped(1, vec![], Some(scope.encode().unwrap()))
            .await;
        assert!(matches!(control, Control::Welcome { .. }));
        if scope.reads.is_some() {
            for view in 1..=3 {
                assert_hidden(&mut s, target, view).await;
            }
        } else {
            subscribe(&mut s, target, 1).await;
            subscribe(&mut s, target, 3).await;
        }
        assert!(matches!(
            read(&mut s, target, 4, vec![], None).await,
            ServerMessage::Refusal(_)
        ));
        if scope.role == Ceiling::Reader {
            let m = event(target, 1, SpaceVerbId::Leave, vec![0; 4], None);
            assert!(!matches!(
                invoke(&mut s, m).await.outcomes[0].kind,
                Outcome::Committed { .. }
            ));
        }
    }
    assert!(matches!(
        server.scoped(1, vec![], Some(vec![255])).await.1,
        Control::Refused { .. }
    ));
    server.stop().await;
}

#[tokio::test]
async fn installed_verbs_use_their_declared_roles() {
    const DECLARED: &str = r#"
import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
import type {AdmitsSender,RequiresOwner,PerUser,Confidential,CurrentPrincipal} from '@commonfabric/pattern-language';
type ListItems = Default<{title:string}[],[]>;
type Private = PerUser<Confidential<ListItems, readonly [{
    type:"https://commonfabric.org/cfc/atom/User"; subject:CurrentPrincipal
}]>>;
type State = {items:ListItems; personal:Private};
const manage = handler<RequiresOwner<{}>,State>((_,s)=>{s.items.push({title:"managed"});});
const add = handler<AdmitsSender<{}>,State>((_,s)=>{
  s.items.push({title:"sent"});
  s.personal.push({title:"private"});
});
const edit = handler<{},State>((_,s)=>{s.items.push({title:"edited"});});
export const List = pattern((s:PatternState<State>)=>({
  manage:manage(s),edit:edit(s),add:add(s),count:s.items.length,saved:s.personal.length
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (saved, _) = save(
        &mut owner,
        target,
        DECLARED,
        None,
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted {
        lock, plan_hash, ..
    } = saved
    else {
        panic!("{saved:?}")
    };
    let lineage = commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap())
        .unwrap()
        .lineage;
    let create = arguments(
        &[
            (1, Value::Bytes(hex::decode(lineage).unwrap())),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    let created = invoke(
        &mut owner,
        event(target, 2, SpaceVerbId::Instantiate, create, None),
    )
    .await;
    let Value::Bytes(id) = result(&created) else {
        panic!()
    };
    let app = (target.0, id.as_slice().try_into().unwrap());
    let describe = Describe {
        space: app.0,
        instance: app.1,
        request_id: 1,
    }
    .encode()
    .unwrap();
    let d = Described::decode(&exchange(&mut owner, describe.clone()).await).unwrap();
    let export = |name: &str| d.exports.iter().find(|v| v.name == name).unwrap();
    assert_eq!(export("edit").requirements, ["reader"]);
    assert_eq!(export("add").requirements, ["sender"]);
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    let mut sender = server.connect(2).await;
    let visible = Described::decode(&exchange(&mut sender, describe.clone()).await).unwrap();
    assert_eq!(visible.exports, [export("add").clone()]);
    assert!(matches!(
        read(&mut sender, app, export("count").id, vec![], None).await,
        ServerMessage::Refusal(_)
    ));
    let call = |n, name| {
        let mut m = event(app, n, SpaceVerbId::Leave, vec![0; 4], None);
        m.plan = Some(plan_hash);
        m.handler = export(name).id;
        m
    };
    // T-SHARE-13. Description and admission use the same installed requirement.
    assert_eq!(export("manage").requirements, ["owner"]);
    commit(
        &mut owner,
        target,
        7,
        SpaceVerb::Grant(person(3), Role::Writer),
    )
    .await;
    let mut writer = server.connect(3).await;
    let description = Described::decode(&exchange(&mut writer, describe.clone()).await).unwrap();
    let verb = description
        .exports
        .iter()
        .find(|v| v.name == "manage")
        .unwrap();
    assert_eq!(
        verb.callable,
        Some(commonfabric_core_abi::describe::Callable::DoesNotMeet)
    );
    assert!(
        matches!(&invoke(&mut writer, call(8,"manage")).await.outcomes[0].kind,
        Outcome::Refused{reason} if reason.class() == ReasonClass::Role(Role::Owner))
    );
    assert!(matches!(
        invoke(&mut owner, call(9, "manage")).await.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    let scope = Scope {
        role: Ceiling::Reader,
        reads: Some(vec![]),
        ..Scope::ALL
    };
    let (mut limited, control) = server
        .scoped(1, vec![], Some(scope.encode().unwrap()))
        .await;
    assert!(matches!(control, Control::Welcome { .. }));
    // The space has no `everyone` entry, so a public bound is sent none of it.
    assert!(Described::decode(&exchange(&mut limited, describe.clone()).await).is_none());
    assert_hidden(&mut limited, app, export("count").id).await;
    // It does not learn either that the act needs another role.
    let hidden = invoke(&mut limited, call(6, "edit")).await;
    assert!(
        matches!(&hidden.outcomes[0].kind, Outcome::Receipt(receipt)
        if matches!(receipt.disposition, commonfabric_core_server::protocol::Disposition::Undisclosed)),
        "{hidden:?}"
    );
    // A bound that names the owner is sent the interface, under its own role.
    let scope = Scope {
        reads: Some(vec![key(1).did().clone()]),
        ..scope
    };
    let (mut limited, control) = server
        .scoped(1, vec![], Some(scope.encode().unwrap()))
        .await;
    assert!(matches!(control, Control::Welcome { .. }));
    let limited_desc = Described::decode(&exchange(&mut limited, describe).await).unwrap();
    assert!(
        limited_desc
            .exports
            .iter()
            .filter(|e| e.callable.is_some())
            .all(|e| (e.name == "manage")
                == (e.callable == Some(commonfabric_core_abi::describe::Callable::DoesNotMeet)))
    );
    assert!(matches!(
        read(&mut limited, app, export("count").id, vec![], None).await,
        ServerMessage::First(_)
    ));
    let result = invoke(&mut limited, call(10, "edit")).await;
    assert_eq!(
        cross_space_verbs::refused(&result.outcomes[0].kind),
        Some(ReasonClass::SCOPE)
    );
    let refused = invoke(&mut sender, call(4, "edit")).await;
    assert!(!matches!(
        refused.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    let accepted = invoke(&mut sender, call(5, "add")).await;
    assert!(
        matches!(accepted.outcomes[0].kind, Outcome::Committed { .. }),
        "{accepted:?}"
    );
    // The sender can write a private row even though the owner cannot read it.
    let saved = export("saved").id;
    assert_value(
        &rows(&mut owner, app, saved, None).await,
        Value::Number(0f64.to_bits()),
    );
    assert!(matches!(
        read(&mut sender, app, saved, vec![], None).await,
        ServerMessage::Refusal(_)
    ));
    commit(
        &mut owner,
        target,
        11,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    assert_value(
        &rows(&mut sender, app, saved, None).await,
        Value::Number(1f64.to_bits()),
    );
    // Only `manage` by the owner and `add` by the sender took effect. The
    // outcome of an edit under the public bound does not say so itself.
    assert_value(
        &rows(&mut owner, app, export("count").id, None).await,
        Value::Number(2f64.to_bits()),
    );
    server.stop().await;
}

// LIFE-15 and the `instantiate` verb let a space hold many unowned instances
// of one lineage. Each one keeps its own rows, takes its own events, and
// serves its own UI view to a browser. A write to one sends nothing to a held
// view of the other, although both share the lineage's relation tables.
#[tokio::test]
async fn two_instances_of_one_lineage_are_independent() {
    const LIST: &str = r#"
import {pattern,handler,UI,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>};
const add = handler<{},State>((_,s)=>{s.items.push({title:"added"});});
export const List = pattern((s:PatternState<State>)=>({
  add:add(s),count:s.items.length,[UI]:<div>{s.items.length}</div>
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (saved, _) = save(&mut owner, target, LIST, None, options(1, Condition::First)).await;
    let SaveResult::Accepted {
        lock, plan_hash, ..
    } = saved
    else {
        panic!("{saved:?}")
    };
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let mut apps = Vec::new();
    for n in [2, 3] {
        let mut m = instantiate(target, &lock, Default::default());
        m.client_event_id = vec![n; 32];
        let created = invoke(&mut owner, m).await;
        let Value::Bytes(id) = result(&created) else {
            panic!("{created:?}")
        };
        apps.push((target.0, <[u8; 32]>::try_from(id.as_slice()).unwrap()));
    }
    assert_ne!(apps[0].1, apps[1].1);
    let describe = Describe {
        space: apps[0].0,
        instance: apps[0].1,
        request_id: 10,
    }
    .encode()
    .unwrap();
    let described = Described::decode(&exchange(&mut owner, describe).await).unwrap();
    let export = |name: &str| {
        described
            .exports
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .id
    };
    let (add, count) = (export("add"), export("count"));

    let before = [
        rows(&mut owner, apps[0], count, None).await,
        rows(&mut owner, apps[1], count, None).await,
    ];
    let mut m = event(apps[0], 20, SpaceVerbId::Leave, vec![0; 4], None);
    m.plan = Some(plan_hash);
    m.handler = add;
    let frame = invoke(&mut owner, m).await;
    assert!(
        matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
        "{frame:?}"
    );
    let after = [
        rows(&mut owner, apps[0], count, None).await,
        rows(&mut owner, apps[1], count, None).await,
    ];
    assert_ne!(before[0], after[0], "the written instance changed");
    assert_eq!(before[1], after[1], "the other instance did not");

    let ui = *lock
        .views
        .active
        .iter()
        .find(|(name, _)| name.ends_with(".[UI]"))
        .unwrap()
        .1;
    let mut browsers = Vec::new();
    for app in &apps {
        let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let (browser, _) =
            socket::subscription(browser, app.0.to_vec(), app.1.to_vec(), false, ui).await;
        browsers.push(browser);
    }

    // A write to one instance sends nothing to a held view of the other.
    let add_to = |app: Space, n: u8| {
        let mut m = event(app, n, SpaceVerbId::Leave, vec![0; 4], None);
        m.plan = Some(plan_hash);
        m.handler = add;
        m
    };
    invoke(&mut owner, add_to(apps[0], 21)).await;
    let delivered = timeout(
        std::time::Duration::from_millis(300),
        socket::receive(&mut browsers[0]),
    )
    .await;
    assert!(
        matches!(&delivered, Ok(ServerMessage::Frame(f)) if !f.deltas.is_empty()),
        "{delivered:?}"
    );
    let quiet = timeout(
        std::time::Duration::from_millis(300),
        socket::receive(&mut browsers[1]),
    )
    .await;
    assert!(quiet.is_err(), "the other instance's view woke: {quiet:?}");

    // The same view does hear a write to its own instance.
    invoke(&mut owner, add_to(apps[1], 22)).await;
    let delivered = timeout(
        std::time::Duration::from_secs(5),
        socket::receive(&mut browsers[1]),
    )
    .await;
    assert!(
        matches!(&delivered, Ok(ServerMessage::Frame(f)) if !f.deltas.is_empty()),
        "{delivered:?}"
    );
    server.stop().await;
}

fn instantiate(
    target: Space,
    lock: &commonfabric_core_compiler::PlanLock,
    inputs: std::collections::BTreeMap<u32, Value>,
) -> EventMessage {
    let args = arguments(
        &[
            (1, Value::Bytes(hex::decode(&lock.lineage).unwrap())),
            (2, Value::Record(inputs)),
            (3, Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    event(target, 2, SpaceVerbId::Instantiate, args, None)
}

async fn rows(s: &mut Socket, app: Space, view: u32, branch: Option<u64>) -> Vec<u8> {
    let response = read(s, app, view, vec![], branch).await;
    let ServerMessage::First(first) = response else {
        panic!("{response:?}")
    };
    first.rows
}

fn ids(rows: &[u8]) -> Vec<[u8; 32]> {
    // The wire carries a placement and a field update for the same row.
    let mut ids = commonfabric_core_abi::resolve::released_rows(rows, false).unwrap();
    ids.sort();
    ids.dedup();
    ids
}

async fn instantiate_root(
    server: &Server,
    entry: &str,
    modules: &[(&str, &str)],
) -> (FrameMessage, commonfabric_core_compiler::PlanLock) {
    let (frame, lock, _) =
        instantiate_bound_root(server, entry, modules, |_| Default::default()).await;
    (frame, lock)
}

async fn instantiate_bound_root(
    server: &Server,
    entry: &str,
    modules: &[(&str, &str)],
    bindings: impl FnOnce(
        &commonfabric_core_compiler::PlanLock,
    ) -> std::collections::BTreeMap<u32, Value>,
) -> (FrameMessage, commonfabric_core_compiler::PlanLock, Space) {
    install_instance(server, 10, entry, modules, bindings, true).await
}

async fn install_instance(
    server: &Server,
    number: u8,
    entry: &str,
    modules: &[(&str, &str)],
    bindings: impl FnOnce(
        &commonfabric_core_compiler::PlanLock,
    ) -> std::collections::BTreeMap<u32, Value>,
    rooted: bool,
) -> (FrameMessage, commonfabric_core_compiler::PlanLock, Space) {
    install_instance_of(server, 1, number, entry, modules, bindings, rooted).await
}

/// Creates the space `number` for the person `owner` and installs an instance
/// in it. The space with the owner's own number is that person's home. In the
/// other spaces of the first person, the second one can write.
async fn install_instance_of(
    server: &Server,
    owner: u8,
    number: u8,
    entry: &str,
    modules: &[(&str, &str)],
    bindings: impl FnOnce(
        &commonfabric_core_compiler::PlanLock,
    ) -> std::collections::BTreeMap<u32, Value>,
    rooted: bool,
) -> (FrameMessage, commonfabric_core_compiler::PlanLock, Space) {
    let (mut owner, lock, target) = save_first(server, owner, number, entry, modules, rooted).await;
    let args = arguments(
        &[
            (1, Value::Bytes(hex::decode(&lock.lineage).unwrap())),
            (2, Value::Record(bindings(&lock))),
            (3, Value::Bool(rooted)),
        ]
        .into(),
    )
    .unwrap();
    let frame = invoke(
        &mut owner,
        event(target, 2, SpaceVerbId::Instantiate, args, None),
    )
    .await;
    (frame, lock, target)
}

/// Makes the first person's home as `cf home setup` does, which also names the
/// texts of the home's first rows.
async fn set_up_home(
    server: &Server,
    modules: &[(&str, &str)],
    bindings: impl FnOnce(
        &commonfabric_core_compiler::PlanLock,
    ) -> std::collections::BTreeMap<u32, Value>,
) -> (FrameMessage, commonfabric_core_compiler::PlanLock, Space) {
    let (mut owner, lock, home) = save_first(server, 1, 1, "main.tsx", modules, true).await;
    let args = arguments(
        &[
            (1, Value::Bytes(hex::decode(&lock.lineage).unwrap())),
            (2, Value::Record(bindings(&lock))),
            (3, Value::Bool(true)),
            (4, Value::Bytes(b"[]".to_vec())),
        ]
        .into(),
    )
    .unwrap();
    let setup = event(home, 2, SpaceVerbId::Instantiate, args, None);
    (invoke(&mut owner, setup).await, lock, home)
}

/// Creates a space as `install_instance_of` does and saves the first revision
/// of a pattern in it. Returns the owner's session, the lock and the space.
async fn save_first(
    server: &Server,
    owner: u8,
    number: u8,
    entry: &str,
    modules: &[(&str, &str)],
    rooted: bool,
) -> (Socket, commonfabric_core_compiler::PlanLock, Space) {
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_ir::plan::LineageId;

    let shared = owner == 1 && number != 1;
    let lineage = LineageId([42; 32]);
    let mut space = genesis(number, owner, 7);
    let mut owner = server.connect(owner).await;
    space.genesis.root = rooted.then_some(lineage);
    space.genesis.sign(&key(number)).unwrap();
    let target = (id(number), create(&mut owner, &space).await);
    if shared {
        commit(
            &mut owner,
            target,
            3,
            SpaceVerb::Grant(person(2), Role::Writer),
        )
        .await;
    }
    let lock = PlanLock::new(hex::encode(lineage.0)).unwrap();
    let save = SourceMessage::SavePattern {
        request_id: 4,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: entry.into(),
            modules: modules
                .iter()
                .map(|&(path, text)| (path.into(), text.into()))
                .collect(),
            lock: Some(lock.to_json().unwrap().into_bytes()),
        },
    };
    let (response, _) = save_message(&mut owner, save, options(1, Condition::First)).await;
    let SaveResult::Accepted { lock, .. } = response else {
        panic!("{response:?}")
    };
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    (owner, lock, target)
}

async fn fresh_ui(entry: &str, modules: &[(&str, &str)]) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (frame, lock) = instantiate_root(&server, entry, modules).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let view = lock
        .views
        .active
        .iter()
        .find(|(name, _)| name.starts_with("entry#") && name.ends_with(".[UI]"))
        .unwrap()
        .1;
    for viewer in [1, 2] {
        let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), viewer).await;
        socket::subscription(browser, id(10).to_vec(), instance.clone(), false, *view).await;
    }
    server.stop().await;
}

#[tokio::test]
async fn bound_root_counter_releases_the_current_value_after_rebind_and_restart() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let input = |lock: &commonfabric_core_compiler::PlanLock| {
        *lock
            .exports
            .active
            .iter()
            .find(|(name, _)| name.starts_with("input:") && name.ends_with(".value"))
            .unwrap()
            .1
    };
    let (frame, lock, target) = instantiate_bound_root(
        &server,
        "main.tsx",
        &[(
            "main.tsx",
            include_str!("../../../../patterns/examples/counter/main.tsx"),
        )],
        |lock| [(input(lock), Value::Number(0))].into(),
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let view = lock.views.active["entry#Counter.[UI]"];
    let app: Space = (id(10), instance.as_slice().try_into().unwrap());
    let subscribe_ui = |addr, value| async move {
        let browser = socket::authenticate_url(format!("ws://{addr}/ws"), 1).await;
        let (_, first) =
            socket::subscription(browser, app.0.to_vec(), app.1.to_vec(), true, view).await;
        assert_value(&first.rows, Value::Number(value));
    };
    subscribe_ui(server.addr, 0).await;
    let mut owner = server.connect(1).await;
    let next = Value::Number(42f64.to_bits());
    let args = arguments(
        &[
            (1, Value::Bytes(instance.clone())),
            (2, Value::Int(input(&lock).into())),
            (3, next.clone()),
        ]
        .into(),
    )
    .unwrap();
    let rebound = invoke(&mut owner, event(target, 5, SpaceVerbId::Bind, args, None)).await;
    result(&rebound);
    assert_value(
        &rows(
            &mut owner,
            app,
            lock.views.active["entry#Counter.value"],
            None,
        )
        .await,
        next,
    );
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    subscribe_ui(server.addr, 42f64.to_bits()).await;
    server.stop().await;
}

#[tokio::test]
async fn fresh_root_lunch_poll() {
    fresh_ui(
        "main.tsx",
        &[(
            "main.tsx",
            include_str!("../../../../patterns/apps/lunch-poll/main.tsx"),
        )],
    )
    .await;
}

fn fabrichat_modules() -> &'static [(&'static str, &'static str)] {
    &[
        (
            "fabrichat/main.tsx",
            include_str!("../../../../patterns/system/fabrichat/main.tsx"),
        ),
        (
            "fabrichat/logic.ts",
            include_str!("../../../../patterns/system/fabrichat/logic.ts"),
        ),
        (
            "fabrichat/membership.ts",
            include_str!("../../../../patterns/system/fabrichat/membership.ts"),
        ),
        (
            "fabrifile/main.tsx",
            include_str!("../../../../patterns/system/fabrifile/main.tsx"),
        ),
        (
            "fabrichat/rows.tsx",
            include_str!("../../../../patterns/system/fabrichat/rows.tsx"),
        ),
        (
            "fabrichat/profile-view.ts",
            include_str!("../../../../patterns/system/fabrichat/profile-view.ts"),
        ),
        (
            "fabrichat/catalog.tsx",
            include_str!("../../../../patterns/system/fabrichat/catalog.tsx"),
        ),
        (
            "fabrichat/note.tsx",
            include_str!("../../../../patterns/system/fabrichat/note.tsx"),
        ),
        (
            "fabrichat/pieces.tsx",
            include_str!("../../../../patterns/system/fabrichat/pieces.tsx"),
        ),
    ]
}

#[tokio::test]
async fn fresh_root_fabrichat() {
    fresh_ui("fabrichat/main.tsx", fabrichat_modules()).await;
}

#[tokio::test]
async fn explicit_empty_attachments_allocate_a_private_member_collection() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (frame, lock, _) =
        instantiate_bound_root(&server, "fabrichat/main.tsx", fabrichat_modules(), |lock| {
            [(
                lock.exports.active["input:entry#FabriChat.attachments"],
                Value::Array(vec![]),
            )]
            .into()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
    socket::subscription(
        browser,
        id(10).to_vec(),
        instance.clone(),
        false,
        lock.views.active["entry#FabriChat.[UI]"],
    )
    .await;
    server.stop().await;
}

#[tokio::test]
async fn fresh_root_topics() {
    fresh_ui(
        "ui.tsx",
        &[
            (
                "ui.tsx",
                include_str!("../../../../patterns/apps/topics/ui.tsx"),
            ),
            (
                "board.ts",
                include_str!("../../../../patterns/apps/topics/board.ts"),
            ),
            (
                "audit.ts",
                include_str!("../../../../patterns/apps/topics/audit.ts"),
            ),
        ],
    )
    .await;
}

#[tokio::test]
async fn fresh_root_shared_note() {
    fresh_ui(
        "main.tsx",
        &[(
            "main.tsx",
            include_str!("../../../../patterns/apps/shared-note/main.tsx"),
        )],
    )
    .await;
}

const SEARCH_MAP: &str = r#"
import {pattern,handler,searchText,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {items:Default<{title:string}[],[]>; suffix:Default<string,"bound">};
const add = handler<{},State>((_,s)=>{s.items.push({title:"alpha"});});
export const List = pattern((s:PatternState<State>)=>({
  add:add(s),
  scores:searchText(s.items,"alpha",{fields:r=>[r.title]}).map(hit=>hit.score),
  hits:searchText(s.items,"alpha",{fields:r=>[r.title]}).map(hit=>s.suffix),
  empty:searchText(s.items,"alpha",{fields:r=>[r.title]}).slice(0,0).map(hit=>s.suffix)
}));
"#;

#[test]
fn search_map_with_external_reads_requires_full_evaluation() {
    use commonfabric_core_compiler::{CompileRequest, CompileResponse, compile_in_process};
    use commonfabric_core_exec::eval::postings::Site;
    use commonfabric_core_ir::plan::{FieldUse, Operator, ViewId, decode_executable};

    let compiled = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), SEARCH_MAP.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: commonfabric_core_compiler::LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(plan),
        ..
    } = compiled
    else {
        panic!("{compiled:?}")
    };
    let mut executable = decode_executable(&plan.plan_bytes).unwrap();
    for name in ["hits", "empty"] {
        let view = ViewId(plan.updated_lock.views.active[&format!("entry#List.{name}")]);
        let query = &executable.queries[&executable.views[&view].query];
        assert!(Site::windowed(&executable, query).is_none(), "{query:?}");
    }
    // Isolate each effect on an otherwise eligible trailing Map. A captured
    // binding can also lower to a Project with explicit arguments.
    let view = ViewId(plan.updated_lock.views.active["entry#List.scores"]);
    let query = &executable.queries[&executable.views[&view].query];
    let site = Site::windowed(&executable, query).expect("score-only map");
    let Operator::Map { function, .. } = query.nodes.last().unwrap().operator else {
        panic!("{query:?}")
    };
    let i = function.0 as usize;
    let input = *executable.inputs.keys().next().unwrap();
    executable.functions[i].effects.reads.inputs.insert(input);
    assert!(Site::windowed(&executable, query).is_none());
    executable.functions[i].effects.reads.inputs.clear();
    executable.functions[i]
        .effects
        .reads
        .fields
        .insert(FieldUse {
            relation: site.relation,
            field: site.columns()[0],
        });
    assert!(Site::windowed(&executable, query).is_none());
}

#[tokio::test]
async fn search_map_reads_a_binding_on_truncated_pages() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (frame, lock) = instantiate_root(&server, "main.tsx", &[("main.tsx", SEARCH_MAP)]).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (id(10), instance.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "add", 5).await;
    invoke_unit(&mut owner, app, "add", 6).await;
    for (name, count, expected) in [("hits", 0, 0), ("hits", 1, 1), ("empty", 2, 0)] {
        let view = lock.views.active[&format!("entry#List.{name}")];
        let ClientMessage::Subscribe(mut m) =
            ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap()
        else {
            panic!()
        };
        m.window.count = count;
        let bytes = m
            .encode_scoped(
                &ReadOptions {
                    once: true,
                    ..Default::default()
                },
                None,
            )
            .unwrap();
        let response = ServerMessage::decode(&exchange(&mut owner, bytes).await).unwrap();
        let ServerMessage::First(first) = response else {
            panic!("{response:?}")
        };
        assert_eq!(ids(&first.rows).len(), expected);
        if expected > 0 {
            assert_value(&first.rows, Value::text(&"bound".into()));
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn fresh_root_reads_undefined_and_defaults_after_restart() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
type State = {title?: string; fallback: Default<string,"No title">};
export const Page = pattern((s: PatternState<State>) => ({
    message: s.title === undefined ? s.fallback : "Defined"
}));
"#;
    let (frame, lock) = instantiate_root(&server, "main.tsx", &[("main.tsx", source)]).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let app = (id(10), instance.as_slice().try_into().unwrap());
    let view = lock.views.active["entry#Page.message"];
    assert_value(
        &rows(&mut owner, app, view, None).await,
        Value::text(&"No title".into()),
    );
    server.stop().await;
}

async fn unit_event(socket: &mut Socket, target: Space, name: &str, nonce: u8) -> EventMessage {
    let describe = Describe {
        space: target.0,
        instance: target.1,
        request_id: 1,
    }
    .encode()
    .unwrap();
    let d = Described::decode(&exchange(socket, describe).await).unwrap();
    let mut verb = event(target, nonce, SpaceVerbId::Leave, vec![0; 4], None);
    verb.handler = d.exports.iter().find(|e| e.name == name).unwrap().id;
    verb.plan = Some(d.plan_hash.0);
    verb
}

async fn invoke_unit(socket: &mut Socket, target: Space, name: &str, nonce: u8) {
    let verb = unit_event(socket, target, name, nonce).await;
    assert_eq!(result(&invoke(socket, verb).await), &Value::Unit);
}

/// The message holds only the name in the pattern. It is the same for every
/// cause, so it tells nothing about what the source of the wish offers.
fn assert_wish_refused(reply: &FrameMessage, name: &str) {
    use commonfabric_core_store::schema::outcome::Detail;
    let message = format!("The wish \"{name}\" is not available.");
    let expected = Detail::Handler(message.encode_utf16().collect());
    assert!(
        matches!(&reply.outcomes[0].kind, Outcome::Refused { reason }
            if reason.detail() == Some(&expected)),
        "{reply:?}"
    );
}

async fn assert_hidden(socket: &mut Socket, app: Space, view: u32) {
    assert!(matches!(
        read(socket, app, view, vec![], None).await,
        ServerMessage::Refusal(RefusalMessage {
            reason: Refusal::NotFound,
            ..
        })
    ));
}

async fn public_profile(scope: &str) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, type PatternState, type Default, type Confidential, type CurrentPrincipal, type SCOPE, type JSX, UI}
    from '@commonfabric/pattern-language';
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type State = {
    displayName: Default<string,"Ada">;
    draft: SCOPE<Confidential<Default<string,"unpublished">, Owner>>;
    preference: SCOPE<Confidential<Default<boolean,false>, readonly [{
        type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
    }]>>;
};
export const Profile = pattern((s: PatternState<State>): {
    name: string; privateDraft: Confidential<string, Owner>; [UI]: JSX.Element;
} => ({name: s.displayName, privateDraft: s.draft, [UI]: <p>{s.displayName}</p>}));
"#.replace("SCOPE", scope).replace("OWNER", &did(&id(1)));
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", &source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let name = lock.views.active["entry#Profile.name"];
    let draft = lock.views.active["entry#Profile.privateDraft"];
    let mut owner = server.connect(1).await;
    commit(
        &mut owner,
        target,
        4,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let scope = Scope {
        role: Ceiling::Reader,
        ..Scope::ALL
    };
    let (mut capped, welcome) = server
        .scoped(3, vec![], Some(scope.encode().unwrap()))
        .await;
    assert!(matches!(welcome, Control::Welcome { .. }));
    assert_value(
        &rows(&mut capped, app, name, None).await,
        Value::text(&"Ada".into()),
    );
    assert_hidden(&mut capped, app, draft).await;
    for actor in [2, 3] {
        let mut member = server.connect(actor).await;
        assert_value(
            &rows(&mut member, app, name, None).await,
            Value::text(&"Ada".into()),
        );
        assert_value(
            &subscribe(&mut member, app, name).await.rows,
            Value::text(&"Ada".into()),
        );
        let public_view = lock.views.active["entry#Profile.[UI]"];
        assert_value(
            &rows(&mut member, app, public_view, None).await,
            Value::text(&"Ada".into()),
        );
        assert_hidden(&mut member, app, draft).await;
        let denied = exchange(&mut member, subscription(app.0, app.1, draft)).await;
        assert!(matches!(
            ServerMessage::decode(&denied).unwrap(),
            ServerMessage::Refusal(RefusalMessage {
                reason: Refusal::NotFound,
                ..
            })
        ));
    }
    assert_value(
        &rows(&mut owner, app, draft, None).await,
        Value::text(&"unpublished".into()),
    );
    for actor in [1, 2] {
        let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), actor).await;
        socket::subscription(
            browser,
            app.0.to_vec(),
            instance.clone(),
            false,
            lock.views.active["entry#Profile.[UI]"],
        )
        .await;
    }
    server.stop().await;
}

#[tokio::test]
async fn public_profile_with_confidential_user_draft() {
    public_profile("PerUser").await;
}

#[tokio::test]
async fn public_profile_with_confidential_session_draft() {
    public_profile("PerSession").await;
}

/// A session that may read public data only gets the same bytes before and
/// after a person stores a private text that a control of the page shows.
#[tokio::test]
async fn a_limited_session_cannot_tell_whether_a_private_text_is_stored() {
    for scope in ["PerUser", "PerSession"] {
        for value in ["s.draft", "s.draft ?? ''"] {
            let dir = tempfile::tempdir().unwrap();
            let server = Server::start(dir.path(), 99).await;
            let source = r#"
import {pattern, handler, type PatternState, type Confidential, type CurrentPrincipal, type SCOPE, UI}
    from '@commonfabric/pattern-language';
type State = {draft: SCOPE<Confidential<string, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}]> | undefined>};
const edit = handler<{detail: {value: string}},State>(({detail},s)=>{s.draft=detail.value;});
const start = handler<void,State>((_,s)=>{s.draft="first draft";});
const write = handler<void,State>((_,s)=>{s.draft="unpublished";});
export const Profile = pattern((s: PatternState<State>) => ({
    start: start(s), write: write(s), [UI]: <cf-input value={VALUE} oncf-input={edit(s)} />
}));
"#
            .replace("SCOPE", scope)
            .replace("VALUE", value);
            let (frame, lock, space) =
                instantiate_bound_root(&server, "main.tsx", &[("main.tsx", &source)], |_| {
                    Default::default()
                })
                .await;
            let Value::Bytes(instance) = result(&frame) else {
                panic!("{frame:?}")
            };
            let app = (id(10), instance.as_slice().try_into().unwrap());
            let view = lock.views.active["entry#Profile.[UI]"];
            let limit = Scope {
                reads: Some(vec![]),
                ..Scope::ALL
            };
            let (mut limited, welcome) = server
                .scoped(1, vec![], Some(limit.encode().unwrap()))
                .await;
            assert!(matches!(welcome, Control::Welcome { .. }));
            let mut full = server.connect(1).await;
            // Data of a space that not everyone may read is outside the limit.
            let open = SpaceVerb::Grant(Subject::Everyone, Role::Reader);
            commit(&mut full, space, 4, open).await;
            let before = read_bytes(&mut limited, app, view, vec![], None).await;
            // Each session has a `PerSession` text of its own.
            invoke_unit(&mut full, app, "start", 5).await;
            let verb = unit_event(&mut limited, app, "write", 6).await;
            let query = OutcomeQuery {
                request_id: 9,
                space_id: app.0,
                target: verb.outcome_target().unwrap(),
                client_event_id: [6; 32],
            };
            let written = invoke(&mut limited, verb).await;
            let Outcome::Receipt(receipt) = &written.replies[0].kind else {
                panic!("{written:?}");
            };
            // Admission of a replacement depends on the private field. The
            // limited session learns only that the event settled (CALL-16).
            assert_eq!(
                receipt.disposition,
                Disposition::Undisclosed,
                "{scope} {value} {receipt:?}"
            );
            assert!(receipt.observation.is_none());
            let found = exchange(&mut limited, query.encode().unwrap()).await;
            let SettledState::Found(hidden) = Settled::decode(&found).unwrap().state else {
                panic!("The limited session lost its receipt");
            };
            assert_eq!(hidden.disposition, Disposition::Undisclosed);
            assert!(hidden.observation.is_none());
            let found = exchange(&mut full, query.encode().unwrap()).await;
            let SettledState::Found(receipt) = Settled::decode(&found).unwrap().state else {
                panic!("The write has no receipt");
            };
            assert!(
                matches!(receipt.disposition, Disposition::Committed { .. }),
                "{scope} {value} {receipt:?}"
            );
            let after = read_bytes(&mut limited, app, view, vec![], None).await;
            // Only the sequence number on the connection can differ.
            let answer = |bytes: &[u8]| {
                let mut message = ServerMessage::decode(bytes).unwrap();
                match &mut message {
                    ServerMessage::First(first) => first.seq = 1,
                    ServerMessage::Refusal(refusal) => refusal.seq = 1,
                    _ => panic!("{message:?}"),
                }
                message.encode().unwrap()
            };
            assert_eq!(answer(&before), answer(&after), "{scope} {value}");
            assert!(!contains_value(&after, Value::text(&"unpublished".into())));
            // The control reads the field, which comes beside the rows of the view.
            // The tab keeps a `PerSession` text, and the server has none to send.
            // The full session sees the second text only for a shared draft.
            let own = read_bytes(&mut full, app, view, vec![], None).await;
            let text = Value::text(&"unpublished".into());
            assert_eq!(contains_value(&own, text), scope == "PerUser", "{value}");
            server.stop().await;
        }
    }
}

#[tokio::test]
async fn confidential_drafts_follow_the_authenticated_user() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, handler, type PatternState, type Default, type Confidential,
    type CurrentPrincipal, type PerUser} from '@commonfabric/pattern-language';
type State = {draft: PerUser<Confidential<Default<string,"empty">, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}]>>};
const edit = handler<void,State>((_,s)=>{s.draft="unpublished";});
export const Profile = pattern((s: PatternState<State>) => ({
    edit: edit(s), draft: s.draft
}));
"#;
    let (frame, lock) = instantiate_root(&server, "main.tsx", &[("main.tsx", source)]).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (id(10), instance.as_slice().try_into().unwrap());
    let draft = lock.views.active["entry#Profile.draft"];
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "edit", 5).await;
    assert_value(
        &rows(&mut server.connect(2).await, app, draft, None).await,
        Value::text(&"empty".into()),
    );
    assert_value(
        &rows(&mut owner, app, draft, None).await,
        Value::text(&"unpublished".into()),
    );
    server.stop().await;
}

/// The page gets a complete input for prediction. Neither the initial value
/// nor the committed count of a second reader uses the first reader's row.
#[tokio::test]
async fn a_directory_page_holds_only_its_readers_personal_count() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {type Default, handler, pattern, type PatternState, type PerUser, UI} from "@commonfabric/pattern-language";
type State = { count: PerUser<Default<number, 41>> };
const count = handler<void, State>((_, s) => { s.count += 1; });
export const Page = pattern((s: PatternState<State>) => ({count: count(s), [UI]: <main>
  <button onClick={count(s)}>Count</button>
  <b>{s.count}</b>
</main>}));"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let view = lock.views.active["entry#Page.[UI]"];
    commit(
        &mut server.connect(1).await,
        target,
        4,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    for (actor, expected) in [(1, 41.0f64), (1, 42.0), (3, 41.0)] {
        let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), actor).await;
        let (mut socket, first) =
            socket::subscription(browser, app.0.to_vec(), instance.clone(), true, view).await;
        // The first word counts the stored rows ahead of any finished windows.
        assert_eq!(&first.rows[..4], &1u32.to_le_bytes());
        assert_value(&first.rows, Value::Number(expected.to_bits()));
        if actor == 1 && expected == 41.0 {
            let mut edit = event(app, 5, SpaceVerbId::Leave, vec![0; 4], None);
            edit.plan = Some(first.dictionaries.plans[4..36].try_into().unwrap());
            edit.handler = *lock.handlers.active.values().next().unwrap();
            let frame = invoke(&mut socket, edit).await;
            assert_eq!(result(&frame), &Value::Unit);
        }
    }
    server.stop().await;
}

#[tokio::test]
async fn browser_keeps_user_drafts_separate_after_a_directory_read() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, handler, type PatternState, type Default, type Confidential,
    type CurrentPrincipal, type PerUser, UI} from '@commonfabric/pattern-language';
type Draft = {body: Confidential<string, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}]>};
type State = {title: Default<string,"Drafts">; drafts: PerUser<Default<Draft[],[]>>};
const edit = handler<void,State>((_,s)=>{s.drafts.push({body:"unpublished"});});
export const Profile = pattern((s: PatternState<State>) => ({
    edit: edit(s), draft: s.drafts.map(d => d.body), [UI]: <p>{s.title}{s.drafts.length}</p>
}));
"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let draft = lock.views.active["entry#Profile.draft"];
    let view = lock.views.active["entry#Profile.[UI]"];
    // Only named members get their principal labels at engine startup.
    commit(
        &mut server.connect(1).await,
        target,
        4,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    let browser = |actor| socket::authenticate_url(format!("ws://{}/ws", server.addr), actor);
    let (mut owner, first) = socket::subscription(
        browser(1).await,
        app.0.to_vec(),
        instance.clone(),
        true,
        view,
    )
    .await;
    assert_value(&first.rows, Value::text(&"Drafts".into()));
    let database = sharded_path(&dir.path().join("directory/data"), app.0).join("space.sqlite");
    let db =
        rusqlite::Connection::open_with_flags(database, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let classes = || {
        db.query_row("SELECT count(*) FROM label_dict", [], |row| {
            row.get::<_, u32>(0)
        })
        .unwrap()
    };
    let before = classes();
    let mut reader = server.connect(3).await;
    assert!(ids(&rows(&mut reader, app, draft, None).await).is_empty());
    assert!(classes() > before);
    let mut edit = event(app, 5, SpaceVerbId::Leave, vec![0; 4], None);
    edit.plan = Some(first.dictionaries.plans[4..36].try_into().unwrap());
    assert_eq!(lock.handlers.active.len(), 1);
    edit.handler = *lock.handlers.active.values().next().unwrap();
    let frame = invoke(&mut owner, edit).await;
    assert_eq!(result(&frame), &Value::Unit);
    assert_value(&frame.deltas[0].delta, Value::Number(1f64.to_bits()));
    let (_, first) = socket::subscription(
        browser(3).await,
        app.0.to_vec(),
        instance.clone(),
        false,
        view,
    )
    .await;
    assert_value(&first.rows, Value::Number(0));
    assert!(ids(&rows(&mut reader, app, draft, None).await).is_empty());
    assert_value(
        &rows(&mut server.connect(1).await, app, draft, None).await,
        Value::text(&"unpublished".into()),
    );
    server.stop().await;
}

#[tokio::test]
async fn sole_representation_policy_attests_the_issuer() {
    representation_policy("RepresentsCurrentUser<Principal>", false).await;
}

#[tokio::test]
async fn representation_floor_requires_the_readers_own_principal() {
    representation_policy(
        r#"RequiresIntegrity<RepresentsCurrentUser<Principal>, readonly [{
            kind: "represents-principal"; subject: CurrentPrincipal
        }]>"#,
        true,
    )
    .await;
}

async fn representation_policy(field: &str, requires_reader: bool) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, handler, type PatternState, type Default, type Principal,
    type RepresentsCurrentUser, type RequiresIntegrity, type CurrentPrincipal} from '@commonfabric/pattern-language';
type State = {profiles: Default<{principal: FIELD}[], []>};
const add = handler<void,State>((_,s,{issuer})=>{s.profiles.push({principal:issuer});});
export const Profile = pattern((s: PatternState<State>) => ({
    add: add(s), people: s.profiles.map(p => p.principal)
}));
"#.replace("FIELD", field);
    let (frame, lock, _) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", &source)],
        |_| Default::default(),
        false,
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (id(10), instance.as_slice().try_into().unwrap());
    let people = lock.views.active["entry#Profile.people"];
    let mut owner = server.connect(1).await;
    assert!(ids(&rows(&mut owner, app, people, None).await).is_empty());
    invoke_unit(&mut owner, app, "add", 5).await;
    assert_value(&rows(&mut owner, app, people, None).await, principal(1));
    if requires_reader {
        assert_hidden(&mut server.connect(2).await, app, people).await;
    } else {
        assert_value(
            &rows(&mut server.connect(2).await, app, people, None).await,
            principal(1),
        );
    }
    let mut stranger = server.connect(3).await;
    assert_hidden(&mut stranger, app, people).await;
    let start = now() / 1000 * 1000;
    let scope = Scope {
        spaces: commonfabric_core_identity::Covered::Only(vec![key(11).did().clone()]),
        ..Scope::ALL
    };
    let link = Delegation::issue(
        &key(1),
        key(4).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        scope,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (mut delegate, welcome) = server.open(4, vec![link.encode().unwrap()]).await;
    assert!(matches!(welcome, Control::Welcome { .. }));
    assert_hidden(&mut delegate, app, people).await;
    server.stop().await;
}

/// LABEL-98 and LABEL-104 preserve both the private reader and the attested identity.
#[tokio::test]
async fn private_home_profile_attests_only_its_owner_across_spaces() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, handler, type PatternState, type Default, type Principal,
    type Confidential, type CurrentPrincipal, type WriteAuthorizedBy, type RepresentsCurrentUser,
    type AuthoredByCurrentUser} from '@commonfabric/pattern-language';
type Private<T> = Confidential<T, readonly [{
    type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal;
}]>;
type State = {
    profiles: Private<Default<{principal: RepresentsCurrentUser<Principal>}[], []>>;
    name: Private<AuthoredByCurrentUser<WriteAuthorizedBy<Default<string, "">, typeof add>>>;
};
const add = handler<void,State>((_,s,{issuer})=>{
    if (s.profiles.length === 0) s.profiles.push({principal: issuer});
    s.name = "Ada";
});
export const Home = pattern((s: PatternState<State>) => {
    const profile = s.profiles.at(0);
    // A direct field copy keeps authorship. Selecting the name by index would drop it.
    return {add: add(s), name: s.name,
        profile: profile === undefined ? undefined : {principal: profile.principal}};
});
"#;
    let (home, _, _) = install_instance(
        &server,
        1,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        true,
    )
    .await;
    let Value::Bytes(instance) = result(&home) else {
        panic!("{home:?}")
    };
    let mut owner = server.connect(1).await;
    let target = (id(1), instance.as_slice().try_into().unwrap());
    invoke_unit(&mut owner, target, "add", 5).await;

    let consumer = r#"
import {pattern, handler, principalOf, type PatternState, type Principal,
    type Default, type PerUser, type Wish} from '@commonfabric/pattern-language';
type State = {
    profile?: Wish<{principal:Principal}, "home", "profile">;
    name?: Wish<string, "home", "name">;
    selected: PerUser<Default<boolean,false>>;
};
const select = handler<void,State>((_,s)=>{s.selected=true;});
export const Chat = pattern((s: PatternState<State>, {viewer}) => ({
    select: select(s), selected: s.selected,
    name: principalOf(s.name, "authored-by") === viewer && s.profile !== undefined &&
        principalOf(s.profile.principal, "represents-principal") === viewer ? s.name : "Unavailable"
}));
"#;
    let (frame, lock) = instantiate_root(&server, "main.tsx", &[("main.tsx", consumer)]).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (id(10), instance.as_slice().try_into().unwrap());
    let view = lock.views.active["entry#Chat.name"];
    assert_value(
        &rows(&mut owner, app, view, None).await,
        Value::text(&"Ada".into()),
    );
    let mut other = server.connect(2).await;
    assert_value(
        &rows(&mut other, app, view, None).await,
        Value::text(&"Unavailable".into()),
    );
    // LANG-12 and LANG-113 bind the verb and read to the same user partition.
    let selected = lock.views.active["entry#Chat.selected"];
    assert_value(
        &rows(&mut other, app, selected, None).await,
        Value::Bool(false),
    );
    invoke_unit(&mut other, app, "select", 6).await;
    assert_value(
        &rows(&mut other, app, selected, None).await,
        Value::Bool(true),
    );
    assert_value(
        &rows(&mut owner, app, selected, None).await,
        Value::Bool(false),
    );
    server.stop().await;
}

#[tokio::test]
async fn optional_wish_is_absent_before_and_after_installing_home_without_the_export() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, type PatternState, UI, type Wish} from '@commonfabric/pattern-language';
type State = {title?: Wish<string,"home","title">};
export const Page = pattern((s: PatternState<State>) => ({
    message: s.title ?? "No title",
    [UI]: <p>{s.title ?? "No title"}</p>
}));
"#;
    let (frame, lock) = instantiate_root(&server, "main.tsx", &[("main.tsx", source)]).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let view = lock.views.active["entry#Page.[UI]"];
    let open = || socket::authenticate_url(format!("ws://{}/ws", server.addr), 1);
    socket::subscription(open().await, id(10).to_vec(), instance.clone(), false, view).await;
    let mut owner = server.connect(1).await;
    let app = (id(10), instance.as_slice().try_into().unwrap());
    let message = lock.views.active["entry#Page.message"];
    assert_value(
        &rows(&mut owner, app, message, None).await,
        Value::text(&"No title".into()),
    );
    let (home, _, _) = install_instance(
        &server,
        1,
        "main.tsx",
        &[("main.tsx", SOURCE)],
        |_| Default::default(),
        true,
    )
    .await;
    assert!(matches!(result(&home), Value::Bytes(_)));
    socket::subscription(open().await, id(10).to_vec(), instance.clone(), false, view).await;
    assert_value(
        &rows(&mut owner, app, message, None).await,
        Value::text(&"No title".into()),
    );
    server.stop().await;
}

/// A wish has to ask for the exact record that the home offers. Otherwise the
/// rest of the page is there, and the page can tell that something is offered.
#[tokio::test]
async fn a_wish_that_does_not_fit_leaves_the_rest_of_the_page() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let home = r#"
import {pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
type State = {name: Default<string,"Ada">; age: Default<number,3>};
export const Home = pattern((s: PatternState<State>) => ({
    profile: {name: s.name, age: s.age}
}));
"#;
    let modules = [("main.tsx", home)];
    install_instance(
        &server,
        1,
        "main.tsx",
        &modules,
        |_| Default::default(),
        true,
    )
    .await;
    let source = r#"
import {handler, isUnavailable, pattern, UI, type Default, type PatternState, type PerSpace,
    type Wish} from '@commonfabric/pattern-language';
type State = {count: PerSpace<Default<number,0>>; people: PerSpace<Default<{name: string}[],[]>>;
    profile?: Wish<{name: string},"home","profile">};
const add = handler<void,State>((_, s) => { s.count = s.count + 1; s.people.push({name: "Ada"}); });
const greet = handler<void,State>((_, s) => {
    if (s.profile !== undefined) s.count = s.count + s.profile.name.length;
});
export const Page = pattern((s: PatternState<State>) => ({
    add: add(s), greet: greet(s), count: s.count,
    offer: isUnavailable(s.profile) ? "Not readable" : s.profile === undefined ? "Make one" : s.profile.name,
    [UI]: <main><p>Rehearsal {s.count}</p><b>{s.profile?.name}</b>
        <ul>{s.people.filter((p) => p.name !== s.profile?.name).map((p) => <li>{p.name}</li>)}</ul></main>
}));
"#;
    let (frame, lock) = instantiate_root(&server, "main.tsx", &[("main.tsx", source)]).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (id(10), instance.as_slice().try_into().unwrap());
    let view = |name: &str| lock.views.active[&format!("entry#Page.{name}")];
    // The second person has no home.
    for (person, offer) in [(1, "Not readable"), (2, "Make one")] {
        let url = format!("ws://{}/ws", server.addr);
        let browser = socket::authenticate_url(url, person).await;
        socket::subscription(
            browser,
            id(10).to_vec(),
            instance.clone(),
            false,
            view("[UI]"),
        )
        .await;
        let mut socket = server.connect(person).await;
        let shown = rows(&mut socket, app, view("offer"), None).await;
        assert_value(&shown, Value::text(&offer.into()));
    }
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "add", 5).await;
    let greet = unit_event(&mut owner, app, "greet", 6).await;
    let refused = invoke(&mut owner, greet).await;
    assert_wish_refused(&refused, "profile");
    let count = rows(&mut owner, app, view("count"), None).await;
    assert_value(&count, Value::Number(1.0_f64.to_bits()));
    // The list of the person whose home does not fit has a reason, which only a
    // page that can show it receives.
    for (person, understands, shown) in [
        (1, vec!["base", "list-reason"], true),
        (1, vec!["base"], false),
        (2, vec!["base"], true),
    ] {
        let url = format!("ws://{}/ws", server.addr);
        let features = understands.iter().map(|name| name.to_string()).collect();
        let browser = socket::browser();
        let (mut page, _) = socket::open_with_features(url, person, browser, None, features).await;
        let request = subscription(app.0, app.1, view("[UI]"));
        let reply = instance_bindings::open_view(&mut page, request).await;
        let first = matches!(reply, ServerMessage::First(_));
        assert_eq!(first, shown, "{person} {understands:?} {reply:?}");
    }
    server.stop().await;
}

/// A session that is limited to the space may not read the person's home. A
/// handler that can go on without the profile still runs, as it does for a
/// person who has none.
#[tokio::test]
async fn a_session_limited_to_the_space_calls_a_handler_with_an_optional_profile() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let home = r#"
import {pattern, type Default, type PatternState} from '@commonfabric/pattern-language';
export const Home = pattern((s: PatternState<{name: Default<string,"Ada">}>) => ({
    profile: {name: s.name}
}));
"#;
    let modules = [("main.tsx", home)];
    install_instance(
        &server,
        1,
        "main.tsx",
        &modules,
        |_| Default::default(),
        true,
    )
    .await;
    let source = r#"
import {handler, isUnavailable, pattern, UI, type Default, type PatternState, type PerSpace,
    type Wish} from '@commonfabric/pattern-language';
type Profile = {name: string};
type State = {
    seen: PerSpace<Default<string,"nobody">>;
    profile?: Wish<Profile,"home","profile">;
    needed: Wish<Profile,"home","profile">;
};
const sign = handler<void,State>((_, s) => { s.seen = s.seen + "," + (s.profile?.name ?? "guest"); });
const need = handler<void,State>((_, s) => { s.seen = s.needed.name; });
export const Page = pattern((s: PatternState<State>) => ({
    sign: sign(s), need: need(s), seen: s.seen,
    offer: isUnavailable(s.profile) ? "Not readable" : s.profile === undefined ? "Make one" : s.profile.name,
    [UI]: <p>{s.seen}</p>
}));
"#;
    let (frame, lock) = instantiate_root(&server, "main.tsx", &[("main.tsx", source)]).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (id(10), instance.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "sign", 1).await;
    let mut seen = "nobody,Ada".to_string();

    let scope = Scope {
        spaces: commonfabric_core_identity::Covered::Only(vec![key(10).did().clone()]),
        ..Scope::ALL
    };
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(1),
        key(4).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        scope.clone(),
        start,
        Some(start + 55000),
    )
    .unwrap();
    let limits = [
        (1, vec![], Some(scope.encode().unwrap())),
        (4, vec![link.encode().unwrap()], None),
    ];
    let mut nonce = 2;
    for (signer, chain, scope) in limits {
        // A program and a browser reach different engines.
        for kind in [ClientKind::Row, socket::browser()] {
            let browser = matches!(kind, ClientKind::Engine(_));
            let case = format!("signer {signer}, browser {browser}");
            let (chain, scope) = (chain.clone(), scope.clone());
            let (mut limited, control, _) = open_enrolled(
                server.addr,
                signer,
                kind,
                chain,
                scope,
                vec![],
                vec!["base".into()],
                None,
            )
            .await;
            assert!(matches!(control, Control::Welcome { .. }), "{case}");
            // The server opens no page for a browser with such a session.
            if !browser {
                let offer = lock.views.active["entry#Page.offer"];
                let shown = rows(&mut limited, app, offer, None).await;
                assert_value(&shown, Value::text(&"Not readable".into()));
            }
            // A session can call a root only after it asked for it itself. It asks
            // before the first call, whose changes come on the same connection.
            let mut calls = vec![];
            for name in ["sign", "need"] {
                calls.push((name, unit_event(&mut limited, app, name, nonce).await));
                nonce += 1;
            }
            for (name, call) in calls {
                let reply = invoke(&mut limited, call).await;
                if name == "need" {
                    assert_wish_refused(&reply, "profile");
                } else {
                    assert_eq!(result(&reply), &Value::Unit, "{case}");
                    seen += ",guest";
                }
            }
            let view = lock.views.active["entry#Page.seen"];
            let shown = rows(&mut owner, app, view, None).await;
            assert_value(&shown, Value::text(&seen.as_str().into()));
        }
    }
    server.stop().await;
}

/// The role that a page shows chooses no address, so it closes no link. An
/// address that code composed stays closed, also where everyone may read.
#[tokio::test]
async fn a_constant_link_opens_in_a_role_view_and_a_composed_one_does_not() {
    const LINKS: &str = r#"<a href="https://example.org">Site</a><a href={"https://example.com/"+myRole()}>Role</a>{myRole()==="owner"?"Owner":"Writer"}"#;
    let page = format!(
        r#"
import {{myRole,pattern,UI,type PatternState}} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{{}}>) => ({{[UI]:<div>{LINKS}</div>}}));
"#
    );
    check_role_link(&page, false).await;
    let mounted = format!(
        r#"
import {{myRole,pattern,UI,type PatternState}} from "@commonfabric/pattern-language";
const Badge = pattern((s: PatternState<{{}}>) => ({{[UI]:<div>{LINKS}</div>}}));
const Panel = pattern((s: PatternState<{{}}>) => ({{[UI]:<section>{{myRole()==="writer" && <Badge/>}}</section>}}));
export const Page = pattern((s: PatternState<{{}}>) => ({{[UI]:<div><Panel/></div>}}));
"#
    );
    check_role_link(&mounted, true).await;
}

#[tokio::test]
async fn mounted_members_follow_grants_and_revocations_through_a_plain_parent() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {members,myRole,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
const Roster = pattern((s: PatternState<{}>) => ({
    [UI]:<div>{myRole()==="writer"?"Writer":"Other"} {members().length}
        {members().map(m=><p>{m.role==="reader"?"Guest":"Member"}</p>)}</div>
}));
const Panel = pattern((s: PatternState<{}>) => ({[UI]:<section><Roster/></section>}));
export const Page = pattern((s: PatternState<{}>) => ({[UI]:<div><Panel/></div>}));
"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let view = lock.views.active["entry#Page.[UI]"];
    let mut owner = server.connect(1).await;
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
    let (mut writer, first) =
        socket::subscription(browser, target.0.to_vec(), instance.clone(), false, view).await;
    let rows = &first.dictionaries.identifiers;
    assert_value(rows, Value::text(&"Writer".into()));
    assert_value(rows, Value::Number(2.0_f64.to_bits()));
    assert_value(rows, Value::text(&"Member".into()));
    for (nonce, change, count) in [
        (11, SpaceVerb::Grant(person(3), Role::Reader), 3.0_f64),
        (12, SpaceVerb::Revoke(person(3)), 2.0),
    ] {
        commit(&mut owner, target, nonce, change).await;
        let (frame, ended) = FrameMessage::decode_batch(&receive(&mut writer).await).unwrap();
        assert!(ended.is_empty());
        let rows = &frame.dictionaries.identifiers;
        assert_value(rows, Value::text(&"Writer".into()));
        assert_value(rows, Value::Number(count.to_bits()));
        assert_eq!(
            contains_value(rows, Value::text(&"Guest".into())),
            count == 3.0
        );
    }
    drop((writer, owner));
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
    let (reader, first) =
        socket::subscription(browser, target.0.to_vec(), instance.clone(), false, view).await;
    assert!(!contains_value(
        &first.dictionaries.identifiers,
        Value::text(&"Guest".into())
    ));
    drop(reader);
    server.stop().await;

    // An authority projection advances the roster without an application write.
    let path = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    commonfabric_core_store::binding::Store::open(path)
        .unwrap()
        .set_member(person(3), Some(Role::Reader))
        .unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut reader = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
    let resume = ClientMessage::Subscribe(SubscribeMessage {
        sub_id: 1,
        request_id: 43,
        space: target.0.to_vec(),
        instance: instance.clone(),
        view,
        parameters: vec![],
        window: ViewWindow {
            cursor: vec![],
            count: 10,
        },
        held_plan_hashes: vec![],
        positions: Some(first.positions),
        include_changes: false,
        session_values: vec![],
    });
    reader
        .send(Message::Binary(resume.encode().unwrap().into()))
        .await
        .unwrap();
    let ServerMessage::First(fresh) = socket::receive(&mut reader).await else {
        panic!("Expected a new checked child projection");
    };
    assert_eq!(fresh.positions, first.positions);
    assert_value(
        &fresh.dictionaries.identifiers,
        Value::text(&"Guest".into()),
    );
    drop(reader);
    server.stop().await;
}

/// The server leaves out an open page that a commit cannot change. This page has
/// no parts, and no row of it changes with the members of the space.
#[tokio::test]
async fn a_page_without_parts_follows_the_roles_of_its_space() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {members,myRole,pattern,UI,type Default,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{notes:Default<{text:string}[],[]>}>) => ({
    [UI]:<div>{myRole()==="writer"?"Writer":"Other"}<b>{members().length}</b>
        <i>{s.notes.length===0?"No notes":"Notes"}</i>
        <p>{members().filter(m=>m.role==="reader").length}</p></div>
}));
"#;
    let modules = [("main.tsx", source)];
    let made = instantiate_bound_root(&server, "main.tsx", &modules, |_| Default::default());
    let (frame, lock, target) = made.await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let view = lock.views.active["entry#Page.[UI]"];
    let mut owner = server.connect(1).await;
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
    let (mut ana, first) =
        socket::subscription(browser, target.0.to_vec(), instance.clone(), false, view).await;
    let word = |text: &str| Value::text(&text.into());
    let count = |members: f64| Value::Number(members.to_bits());
    for value in [word("Writer"), count(2.0), count(0.0)] {
        assert_value(&first.rows, value);
    }
    // The role of the viewer changes, and then that of somebody else. A frame
    // has only the values that differ.
    for (nonce, change, values) in [
        (
            11,
            SpaceVerb::Grant(person(2), Role::Reader),
            [word("Other"), count(1.0)],
        ),
        (
            12,
            SpaceVerb::Grant(person(2), Role::Writer),
            [word("Writer"), count(0.0)],
        ),
        (
            13,
            SpaceVerb::Grant(person(3), Role::Reader),
            [count(3.0), count(1.0)],
        ),
        (
            14,
            SpaceVerb::Grant(person(3), Role::Writer),
            [count(0.0), count(0.0)],
        ),
        (15, SpaceVerb::Revoke(person(3)), [count(2.0), count(2.0)]),
    ] {
        commit(&mut owner, target, nonce, change).await;
        let (frame, ended) = FrameMessage::decode_batch(&receive(&mut ana).await).unwrap();
        assert!(ended.is_empty(), "{nonce}");
        let [delta] = &frame.deltas[..] else {
            panic!("{nonce} {frame:?}")
        };
        for value in values {
            assert_value(&delta.delta, value);
        }
    }
    commit(&mut owner, target, 16, SpaceVerb::Revoke(person(2))).await;
    let ended = receive(&mut ana).await;
    assert!(FrameMessage::decode_batch(&ended).is_err(), "{ended:?}");
    server.stop().await;
}

/// The browser makes the list of members itself. It gets the members again when
/// one of them has another role, also if nothing else on the page changes.
/// This is about the members that arrive.
/// `a_page_without_parts_follows_the_roles_of_its_space` covers whether a changed
/// role alone makes the server compute a page.
#[tokio::test]
async fn a_page_gets_the_members_again_when_a_role_changes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {members,pattern,UI,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((s: PatternState<{}>) => ({
    [UI]:<div>{members().map(m=><p>{m.role==="reader"?"Guest":"Member"}</p>)}</div>
}));
"#;
    let modules = [("main.tsx", source)];
    let made = instantiate_bound_root(&server, "main.tsx", &modules, |_| Default::default());
    let (frame, lock, target) = made.await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let view = lock.views.active["entry#Page.[UI]"];
    let mut owner = server.connect(1).await;
    commit(
        &mut owner,
        target,
        11,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
    let (mut ana, first) =
        socket::subscription(browser, target.0.to_vec(), instance.clone(), false, view).await;
    // A member's entry has the role, a flag, and the person.
    let has = |bytes: &[u8], role: Role| {
        let mut entry = vec![role as u8, 1];
        let Subject::Principal(ben) = person(3) else {
            unreachable!()
        };
        entry.extend(ben.0);
        bytes.windows(entry.len()).any(|part| part == entry)
    };
    assert!(has(&first.dictionaries.identifiers, Role::Reader));
    for (nonce, role, before) in [
        (12, Role::Writer, Role::Reader),
        (13, Role::Reader, Role::Writer),
    ] {
        commit(&mut owner, target, nonce, SpaceVerb::Grant(person(3), role)).await;
        let (frame, _) = FrameMessage::decode_batch(&receive(&mut ana).await).unwrap();
        let members = &frame.dictionaries.identifiers;
        assert!(has(members, role) && !has(members, before), "{role:?}");
    }
    server.stop().await;
}

#[tokio::test]
async fn live_presence_survives_mounted_membership_changes() {
    use commonfabric_core_abi::session::CoreSupport;
    use commonfabric_core_protocol::{
        payload::{evidence::Binary, server::values},
        presence::{Channel, FEATURE, Owner, Presence, PresenceLimits, Present, Room, Update},
        wire::Writer,
    };

    let mut config = SessionConfig {
        presence: Some(PresenceLimits {
            max_presence_bytes: 64,
            max_presence_rate_per_sec: 30,
            max_room_entries: 8,
            max_principal_room_entries: 2,
            presence_flush_interval_ms: 16,
        }),
        ..Default::default()
    };
    config.features.offers.push(FEATURE.into());
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start_with(dir.path(), 99, config).await;
    let source = r#"
import {handler,members,pattern,present,UI,type PatternState,type Presence} from "@commonfabric/pattern-language";
type State = {pointer:Presence<number>};
const move = handler<void,State>((_,s)=>{s.pointer=3;});
const Roster = pattern((s: PatternState<{}>) => ({[UI]:<p>{members().length}</p>}));
export const Page = pattern((s: PatternState<State>) => ({
    [UI]:<div><button onClick={move(s)}>Move</button><Roster/>
        {present(s.pointer).map(e=><span>{e.value}</span>)}</div>
}));
"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let view = lock.views.active["entry#Page.[UI]"];
    let relation = lock.relations.active["entry#Page/Presence"];
    let room = Room {
        space: target.0,
        owner: Owner::Instance(instance.as_slice().try_into().unwrap()),
        field: lock.fields[&relation].active["pointer"],
        channel: Channel::Field,
    };
    let join = |signer| async move {
        let (browser, _) = socket::open_with_features(
            format!("ws://{}/ws", server.addr),
            signer,
            ClientKind::Engine(CoreSupport {
                formats: vec![1],
                profiles: vec![commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE.0],
            }),
            None,
            vec!["base".into(), FEATURE.into()],
        )
        .await;
        let (mut tab, first) =
            socket::subscription(browser, target.0.to_vec(), instance.clone(), false, view).await;
        assert_value(&first.dictionaries.identifiers, Value::number(2.));
        let initial = Presence::decode(&receive(&mut tab).await).unwrap();
        assert_eq!(initial.room, room);
        assert_eq!(
            initial.update,
            Update::Delta {
                changed: vec![],
                removed: vec![]
            }
        );
        tab
    };
    let mut owner = join(1).await;
    let mut writer = join(2).await;
    for (n, change, count) in [
        (11, SpaceVerb::Grant(person(3), Role::Reader), 3.),
        (12, SpaceVerb::Revoke(person(3)), 2.),
    ] {
        commit(&mut owner, target, n, change).await;
        let (frame, ended) = FrameMessage::decode_batch(&receive(&mut writer).await).unwrap();
        assert!(ended.is_empty());
        assert_value(&frame.dictionaries.identifiers, Value::number(count));

        let mut label = Writer::payload();
        commonfabric_core_kernel::Label::default()
            .write(&mut label)
            .unwrap();
        let mut value = Writer::payload();
        values(&mut value, &Value::number(f64::from(n)), 0).unwrap();
        let publication = Present {
            room,
            sub_id: 1,
            label: label.finish(),
            value: Some(value.finish()),
        };
        owner
            .send(Message::Binary(publication.encode().unwrap().into()))
            .await
            .unwrap();
        let presence = Presence::decode(&receive(&mut writer).await).unwrap();
        assert_eq!(presence.room, room);
        let Update::Delta { changed, removed } = presence.update else {
            panic!("{presence:?}")
        };
        assert!(removed.is_empty());
        assert_eq!(changed.len(), 1);
        assert_eq!(changed[0].principal, id(1));
        assert_eq!(changed[0].value, publication.value.unwrap());
    }
    drop((writer, owner));
    server.stop().await;
}

async fn check_role_link(source: &str, mounted: bool) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let view = lock.views.active["entry#Page.[UI]"];
    let mut owner = server.connect(1).await;
    for everyone in [false, true] {
        if everyone {
            let grant = SpaceVerb::Grant(Subject::Everyone, Role::Reader);
            commit(&mut owner, target, 11, grant).await;
        }
        let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 2).await;
        let (writer, first) =
            socket::subscription(browser, target.0.to_vec(), instance.clone(), false, view).await;
        // The browser policy carries child window edits in the identifier table.
        let rows = if mounted {
            &first.dictionaries.identifiers
        } else {
            &first.rows
        };
        assert_value(rows, Value::text(&"Writer".into()));
        assert_value(rows, Value::Opaque(b"https://example.org".to_vec()));
        assert_value(rows, Value::Opaque(vec![]));
        let composed = b"https://example.com/writer";
        assert!(!rows.windows(composed.len()).any(|bytes| bytes == composed));
        drop(writer);
    }
    drop(owner);
    server.stop().await;
}

#[tokio::test]
async fn a_view_that_makes_a_request_can_be_read_on_a_branch() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {generateText, pattern, type PatternState, type Default, UI} from '@commonfabric/pattern-language';
type State = {title:Default<string,"orchid">};
export const Page = pattern((s: PatternState<State>) => {
    const answer = generateText({prompt:s.title});
    return {[UI]:<p>{s.title}: {answer.error ?? "waiting"}</p>};
});
"#;
    let modules = [("main.tsx", source)];
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &modules, |_| Default::default()).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let path = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    let position = one(installed::batch(&path).to_le_bytes());
    let fork = event(target, 5, SpaceVerbId::Branch, position, None);
    let frame = invoke(&mut owner, fork).await;
    let Value::Bytes(id) = result(&frame) else {
        panic!("{frame:?}")
    };
    let branch = u64::from_le_bytes(id.as_slice().try_into().unwrap());
    let view = lock.views.active["entry#Page.[UI]"];
    for scope in [None, Some(branch)] {
        let mut reader = server.connect(1).await;
        let rows = rows(&mut reader, app, view, scope).await;
        // No payer is configured for the model.
        assert_value(&rows, Value::Text("MissingService".into()));
    }
    server.stop().await;
    // From its next start on, the space opens with this instance as its root.
    let server = Server::start(dir.path(), 99).await;
    let rows = rows(&mut server.connect(1).await, app, view, None).await;
    assert_value(&rows, Value::Text("MissingService".into()));
    server.stop().await;
}

#[tokio::test]
async fn t_label_42_branch_and_main_withhold_a_composed_url_from_browser_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {handler, pattern, type PatternState, type Default, UI} from '@commonfabric/pattern-language';
type State = {query:Default<string,"orchid">; url:Default<string,"">};
const search = handler<{},State>((_,s) => {s.url="https://search.test/?q="+s.query;});
export const Page = pattern((s: PatternState<State>) => ({
    search:search(s), length:s.url.length,
    [UI]:<div><a href="tel:+15550123">Call</a><a href={s.url}>Search ({s.url.length})</a></div>
}));
"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let path = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    let fork = event(
        target,
        5,
        SpaceVerbId::Branch,
        one(installed::batch(&path).to_le_bytes()),
        None,
    );
    let frame = invoke(&mut owner, fork).await;
    let Value::Bytes(id) = result(&frame) else {
        panic!("{frame:?}")
    };
    let branch = u64::from_le_bytes(id.as_slice().try_into().unwrap());
    let view = lock.views.active["entry#Page.[UI]"];
    let request = ClientMessage::decode(&subscription(app.0, app.1, view)).unwrap();
    let search = ClientMessage::Event(unit_event(&mut owner, app, "search", 6).await);
    for scope in [None, Some(branch)] {
        let reply = exchange(&mut owner, search.encode_scoped(scope).unwrap()).await;
        assert_eq!(
            result(&FrameMessage::decode_batch(&reply).unwrap().0),
            &Value::Unit
        );
        let mut browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let bytes = exchange(&mut browser, request.encode_scoped(scope).unwrap()).await;
        let ServerMessage::First(first) = ServerMessage::decode(&bytes).unwrap() else {
            panic!("Expected first on {scope:?}")
        };
        let contains = |needle: &[u8]| bytes.windows(needle.len()).any(|w| w == needle);
        assert!(contains(b"tel:+15550123"));
        let url = "https://search.test/?q=orchid";
        assert_value(&first.rows, Value::Number((url.len() as f64).to_bits()));
        let plain = ClientMessage::decode(&subscription(
            app.0,
            app.1,
            lock.views.active["entry#Page.length"],
        ))
        .unwrap();
        let mut other = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        let plain = exchange(&mut other, plain.encode_scoped(scope).unwrap()).await;
        assert!(matches!(
            ServerMessage::decode(&plain),
            Ok(ServerMessage::First(_))
        ));
        let contains =
            |needle: &[u8]| contains(needle) || plain.windows(needle.len()).any(|w| w == needle);
        assert!(!contains(url.as_bytes()));
        assert!(!contains(
            &url.encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect::<Vec<_>>()
        ));
    }
    server.stop().await;
}

#[tokio::test]
async fn attached_browser_receives_its_committed_space_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, UI, type PatternState, type Default} from '@commonfabric/pattern-language';
export const Page = pattern((s: PatternState<{title:Default<string,"Page">}>) => ({ [UI]: <div>{s.title}</div> }));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let mount = || async {
        let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        socket::subscription(
            browser,
            target.0.to_vec(),
            instance.clone(),
            false,
            lock.views.active["entry#Page.[UI]"],
        )
        .await
        .0
    };
    let mut browser = mount().await;
    let mut observer = mount().await;
    let reply = commit(&mut browser, target, 9, SpaceVerb::Delete(target.0)).await;
    assert!(
        matches!(&reply.replies[0].kind, Outcome::Receipt(r) if matches!(r.disposition, Disposition::Committed { .. }))
    );
    let (frame, ended) = FrameMessage::decode_batch(&receive(&mut observer).await).unwrap();
    assert!(frame.replies.is_empty());
    assert_eq!(ended.len(), 1);
    assert_eq!((ended[0].sub_id, ended[0].request_id), (1, 42));
    server.stop().await;
}

#[tokio::test]
async fn an_event_reads_an_optional_wish_as_absent_without_a_root() {
    absent_wish_in_a_handler(false).await;
}

#[tokio::test]
async fn an_event_reads_an_optional_wish_as_absent_when_the_root_lacks_the_export() {
    absent_wish_in_a_handler(true).await;
}

async fn absent_wish_in_a_handler(rooted: bool) {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {handler, pattern, type AdmitsSender, type PatternState, type Default, UI, type Wish} from '@commonfabric/pattern-language';
type State = {title?: Wish<string,"space","missing">, status: Default<string,"waiting">};
const update = handler<void,State>((_,s) => {s.status = `${s.status}, ${s.title ?? "no title"}`;});
const reset = handler<AdmitsSender<{}>,Pick<State,"status">>((_,s) => {s.status = "reset";});
const note = handler<AdmitsSender<{}>,State>((_,s) => {s.status = s.title ?? "no title";});
export const Page = pattern((s: PatternState<State>) => ({
    status: s.status, update: update(s), reset: reset(s), note: note(s),
    [UI]: <button onClick={update(s)}>{s.title ?? s.status}</button>
}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        rooted,
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    let status = lock.views.active["entry#Page.status"];
    assert_value(
        &rows(&mut owner, app, status, None).await,
        Value::text(&"waiting".into()),
    );
    invoke_unit(&mut owner, app, "update", 8).await;
    assert_value(
        &rows(&mut owner, app, status, None).await,
        Value::text(&"waiting, no title".into()),
    );

    let mut action = unit_event(&mut owner, app, "update", 9).await;
    action.handler = lock.handlers.active["entry#update"];
    let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let (mut browser, _) = socket::subscription(
        browser,
        app.0.to_vec(),
        instance.clone(),
        false,
        lock.views.active["entry#Page.[UI]"],
    )
    .await;
    let reply = invoke(&mut browser, action).await;
    assert_eq!(result(&reply), &Value::Unit);
    assert_eq!(reply.deltas.len(), 1);
    assert_value(
        &rows(&mut owner, app, status, None).await,
        Value::text(&"waiting, no title, no title".into()),
    );

    // Someone who may not read the space may not learn what its root offers.
    let grant = SpaceVerb::Grant(person(2), Role::Sender);
    commit(&mut owner, target, 11, grant).await;
    let mut sender = server.connect(2).await;
    invoke_unit(&mut sender, app, "reset", 12).await;
    let call = unit_event(&mut sender, app, "note", 13).await;
    let reply = invoke(&mut sender, call).await;
    assert_wish_refused(&reply, "missing");
    server.stop().await;
}

#[tokio::test]
async fn rootless_directory_releases_explicit_browser_instances() {
    type Case = (&'static str, &'static [(&'static str, &'static str)]);
    let cases: &[Case] = &[
        (
            "Topics",
            &[
                (
                    "main.tsx",
                    include_str!("../../../../patterns/apps/topics/ui.tsx"),
                ),
                (
                    "board.ts",
                    include_str!("../../../../patterns/apps/topics/board.ts"),
                ),
                (
                    "audit.ts",
                    include_str!("../../../../patterns/apps/topics/audit.ts"),
                ),
            ],
        ),
        (
            "LunchPoll",
            &[(
                "main.tsx",
                include_str!("../../../../patterns/apps/lunch-poll/main.tsx"),
            )],
        ),
        ("FabriChat", fabrichat_modules()),
    ];
    for (name, modules) in cases {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let (frame, lock, target) = install_instance(
            &server,
            10,
            modules[0].0,
            modules,
            |lock| {
                if *name == "FabriChat" {
                    [(
                        lock.exports.active["input:entry#FabriChat.attachments"],
                        Value::Array(vec![]),
                    )]
                    .into()
                } else {
                    Default::default()
                }
            },
            false,
        )
        .await;
        let Value::Bytes(instance) = result(&frame) else {
            panic!("{frame:?}")
        };
        let view = lock
            .views
            .active
            .iter()
            .find(|(k, _)| k.starts_with("entry#") && k.ends_with(".[UI]"))
            .unwrap()
            .1;
        let browser = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
        socket::subscription(browser, target.0.to_vec(), instance.clone(), false, *view).await;
        server.stop().await;
    }
}

#[tokio::test]
async fn fresh_root_rejects_omitted_required_input() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
export const Page = pattern((s: PatternState<{title: string}>) => ({[UI]: <p>{s.title}</p>}));
"#;
    let (frame, _) = instantiate_root(&server, "main.tsx", &[("main.tsx", source)]).await;
    assert!(
        matches!(&frame.replies[0].kind, Outcome::Rejected {reason} if reason.class() == ReasonClass::Invalid),
        "{frame:?}"
    );
    server.stop().await;
}

#[tokio::test]
async fn instantiate_recovers_one_instance_after_interrupted_publication() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (lock, _) = install(&mut owner, target).await;
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let m = instantiate(target, &lock, Default::default());
    let site = m.outcome_target().unwrap();
    let digest = content_hash(&[id(1), site, [2; 32]].concat());
    let data = sharded_path(&dir.path().join("directory/data"), target.0);
    let record = data.join(format!("receipt-{}", hex::encode(digest)));
    let start = now() / 1000 * 1000;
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
    let (mut device, control) = server.open(2, vec![link.encode().unwrap()]).await;
    assert!(matches!(control, Control::Welcome { .. }));
    let first = invoke(&mut device, m.clone()).await;
    assert!(matches!(first.outcomes[0].kind, Outcome::Committed { .. }));
    server.stop().await;
    assert!(!record.exists());
    let committed = {
        let store =
            commonfabric_core_store::binding::Store::open(data.join("space.sqlite")).unwrap();
        let ingress = store
            .reader()
            .unwrap()
            .read(|s| {
                let head = s.image_positions()?;
                Ok(
                    commonfabric_core_store::log::read_batch(s, head.generation, head.batch)?
                        .unwrap()
                        .events[0]
                        .ingress,
                )
            })
            .unwrap();
        let provenance = store.event_provenance(ingress).unwrap().unwrap();
        assert_eq!(provenance.delegate, PrincipalId(id(2)));
        assert_eq!(provenance.delegation_ids, [link.id]);
        let space = core::SpaceInstance::open(store, true).unwrap();
        let instances = space.instances(PrincipalId(id(1))).unwrap();
        assert_eq!(instances.len(), 1);
        *instances[0].instance_id.as_bytes()
    };
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let query = OutcomeQuery {
        request_id: 9,
        space_id: target.0,
        target: site,
        client_event_id: [2; 32],
    };
    let found = exchange(&mut owner, query.encode().unwrap()).await;
    let SettledState::Found(receipt) = Settled::decode(&found).unwrap().state else {
        panic!()
    };
    assert!(!record.with_extension("provenance").exists());
    let retry = invoke(&mut owner, m).await;
    assert_eq!(retry.replies[0].kind, Outcome::Receipt(Box::new(receipt)));
    assert_eq!(result(&retry), &Value::Bytes(committed.to_vec()));
    assert_eq!(ids(&rows(&mut owner, target, 9, None).await), [committed]);
    server.stop().await;
}

const INBOX: &str = r#"
import {pattern,handler,type PatternState,type Default,type Principal} from '@commonfabric/pattern-language';
type State = {owner:Principal; items:Default<{title:string}[],[]>};
import type {AdmitsSender} from '@commonfabric/pattern-language';
/// @description deliver Deliver an item.
const deliver = handler<AdmitsSender<{}>,State>((_,s)=>{s.items.push({title:"delivered"});});
const record = handler<{},State>((_,s,{issuer})=>{
  if (issuer !== s.owner) throw new Error("Owner required");
  s.items.push({title:"recorded"});
});
export const Inbox = pattern((s:PatternState<State>,{viewer})=>{
  const items = s.items.filter((_)=>viewer===s.owner);
  return {items:items.map((row)=>row.title),summary:items.length,deliver:deliver(s),record:record(s)};
});
"#;

fn principal(n: u8) -> Value {
    Value::text(&commonfabric_core_ir::plan::Text::from(
        did(&id(n)).as_str(),
    ))
}

struct Inbox {
    app: Space,
    input: u32,
    description: Described,
}

impl Inbox {
    async fn install(owner: &mut Socket, target: Space) -> Self {
        Self::install_source(owner, target, INBOX).await
    }

    async fn install_source(owner: &mut Socket, target: Space, source: &str) -> Self {
        let (saved, o) = save(owner, target, source, None, options(1, Condition::First)).await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?} {o:?}")
        };
        let lock = commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap())
            .unwrap();
        Self::bind(owner, target, &lock).await
    }

    async fn bind(
        owner: &mut Socket,
        target: Space,
        lock: &commonfabric_core_compiler::PlanLock,
    ) -> Self {
        let input = *lock
            .exports
            .active
            .iter()
            .find(|(name, _)| name.starts_with("input:") && name.ends_with(".owner"))
            .unwrap()
            .1;
        let created = invoke(
            owner,
            instantiate(
                target,
                lock,
                [(
                    input,
                    Value::Record([(1, principal(1)), (2, Value::Int(0))].into()),
                )]
                .into(),
            ),
        )
        .await;
        let Value::Bytes(id) = result(&created) else {
            panic!()
        };
        let app = (target.0, id.as_slice().try_into().unwrap());
        let describe = Describe {
            space: app.0,
            instance: app.1,
            request_id: 1,
        }
        .encode()
        .unwrap();
        let description = Described::decode(&exchange(owner, describe).await).unwrap();
        Self {
            app,
            input,
            description,
        }
    }

    fn rebind(&self, target: Space, n: u8, value: Value) -> EventMessage {
        let args = arguments(
            &[
                (1, Value::Bytes(self.app.1.to_vec())),
                (2, Value::Int(self.input.into())),
                (3, value),
            ]
            .into(),
        )
        .unwrap();
        event(target, n, SpaceVerbId::Bind, args, None)
    }

    fn export(&self, name: &str) -> u32 {
        self.description
            .exports
            .iter()
            .find(|e| e.name == name)
            .unwrap()
            .id
    }

    fn call(&self, n: u8, name: &str) -> EventMessage {
        let mut m = event(self.app, n, SpaceVerbId::Leave, vec![0; 4], None);
        m.handler = self.export(name);
        m.plan = Some(self.description.plan_hash.0);
        m
    }

    async fn assert_items(&self, s: &mut Socket, branch: Option<u64>, expected: &[&str]) {
        let value = rows(s, self.app, self.export("items"), branch).await;
        assert_value(
            &value,
            Value::Array(
                expected
                    .iter()
                    .map(|t| Some(Value::text(&commonfabric_core_ir::plan::Text::from(*t))))
                    .collect(),
            ),
        );
    }
}

fn contains_value(rows: &[u8], value: Value) -> bool {
    // Skip the single-field argument count and ID to match the typed value.
    let encoded = arguments(&[(1, value)].into()).unwrap();
    rows.windows(encoded.len() - 8).any(|v| v == &encoded[8..])
}

#[track_caller]
fn assert_value(rows: &[u8], value: Value) {
    assert!(contains_value(rows, value), "{rows:?}");
}

/// The next server opens the space after such a refusal and answers the same.
#[tokio::test]
async fn a_writer_who_grants_a_role_is_told_that_it_needs_an_owner() {
    let dir = tempfile::tempdir().unwrap();
    let verb = SpaceVerb::Grant(person(3), Role::Reader);
    let mut grant = None;
    for _ in 0..2 {
        let server = Server::start(dir.path(), 99).await;
        if grant.is_none() {
            let (mut owner, target) = setup(&server).await;
            let role = SpaceVerb::Grant(person(2), Role::Writer);
            commit(&mut owner, target, 3, role).await;
            grant = Some(event(target, 4, verb.id(), verb.arguments(), None));
        }
        let mut writer = server.connect(2).await;
        let denied = invoke(&mut writer, grant.clone().unwrap()).await;
        assert!(
            matches!(&denied.replies[0].kind, Outcome::Rejected { reason }
                if reason.class() == ReasonClass::Role(Role::Owner)),
            "{denied:?}"
        );
        drop(writer);
        server.stop().await;
    }
}

#[tokio::test]
async fn a_repeated_write_keeps_its_role_refusal_after_a_restart_and_a_promotion() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let source = INBOX.replace("AdmitsSender<{}>", "{}");
    let inbox = Inbox::install_source(&mut owner, target, &source).await;
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let mut reader = server.connect(2).await;
    let request = inbox.call(4, "deliver");
    let refused = |frame: &FrameMessage| {
        let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
            panic!("Expected a durable receipt: {frame:?}");
        };
        assert!(
            matches!(&receipt.disposition, call::Disposition::Refused { reason }
            if reason.class() == ReasonClass::Role(Role::Writer)),
            "{frame:?}"
        );
    };
    refused(&invoke(&mut reader, request.clone()).await);
    commit(
        &mut owner,
        target,
        5,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut writer = server.connect(2).await;
    refused(&invoke(&mut writer, request).await);
    assert_eq!(
        result(&invoke(&mut writer, inbox.call(6, "deliver")).await),
        &Value::Unit
    );
    let mut owner = server.connect(1).await;
    inbox.assert_items(&mut owner, None, &["delivered"]).await;
    server.stop().await;
}

#[tokio::test]
async fn sender_and_delegated_exports_keep_their_callers_authority() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let inbox = Inbox::install(&mut owner, target).await;
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    let mut sender = server.connect(2).await;
    assert!(matches!(
        invoke(&mut sender, inbox.call(4, "record")).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    assert_eq!(
        result(&invoke(&mut sender, inbox.call(5, "deliver")).await),
        &Value::Unit
    );
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(1),
        key(3).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (mut delegate, control) = server.open(3, vec![link.encode().unwrap()]).await;
    assert!(matches!(control, Control::Welcome { .. }));
    assert_eq!(
        result(&invoke(&mut delegate, inbox.call(6, "record")).await),
        &Value::Unit
    );
    inbox
        .assert_items(&mut owner, None, &["delivered", "recorded"])
        .await;
    server.stop().await;
}

/// Sends one event as the principal and one through a session that acts for
/// them, and compares the claims the stored values hold.
#[tokio::test]
async fn text_a_delegate_writes_never_holds_its_principals_authorship() {
    let source = r#"
import {pattern, handler, principalOf, type PatternState, type Default,
    type AuthoredByCurrentUser, type AuthoredForCurrentUser,
    type PerSpace, type Confidential, type WriteAuthorizedBy} from '@commonfabric/pattern-language';
type Text = Default<string, "">;
type State = {
    direct: AuthoredByCurrentUser<WriteAuthorizedBy<Text, typeof write>>;
    either: AuthoredForCurrentUser<WriteAuthorizedBy<Text, typeof write>>;
    shared: PerSpace<Confidential<AuthoredForCurrentUser<WriteAuthorizedBy<Text, typeof write>>, readonly [{
        type: "https://commonfabric.org/cfc/atom/Caveat";
        kind: "prompt-injection-risk-unscreened";
        source: "cfrow1:2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a2a";
    }]>>;
};
const write = handler<{text:string},State>(({text},s)=>{
    s.direct = text;
    s.either = text;
    s.shared = text;
});
export const Page = pattern((s: PatternState<State>, {viewer}) => ({
    write: write(s),
    original: s.shared,
    derived: "title: " + s.shared,
    authorship: "shared"
        + (principalOf(s.shared, "authored-by") === viewer ? " direct" : "")
        + (principalOf(s.shared, "authored-for") === viewer ? " for" : ""),
    claims: "claims"
        + (principalOf(s.direct, "authored-by") === viewer ? " direct-by" : "")
        + (principalOf(s.direct, "authored-for") === viewer ? " direct-for" : "")
        + (principalOf(s.either, "authored-by") === viewer ? " either-by" : "")
        + (principalOf(s.either, "authored-for") === viewer ? " either-for" : "")
}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (frame, lock) = instantiate_root(&server, "main.tsx", &[("main.tsx", source)]).await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let app: Space = (id(10), instance.as_slice().try_into().unwrap());
    let start = now() / 1000 * 1000;
    let mut owner = server.connect(1).await;
    let mut bea = server.connect(2).await;
    let describe = Describe {
        space: app.0,
        instance: app.1,
        request_id: 1,
    }
    .encode()
    .unwrap();
    let described = Described::decode(&exchange(&mut owner, describe).await).unwrap();
    let write = described
        .exports
        .iter()
        .find(|e| e.name == "write")
        .unwrap();
    let Some(commonfabric_core_protocol::describe::Type::Record(fields)) = &write.event else {
        panic!("{write:?}")
    };
    let text = fields[0].id;
    let view = lock.views.active["entry#Page.claims"];
    let by_person = "claims direct-by direct-for either-by either-for";
    let by_delegate = "claims direct-for either-for";
    for (person, agent) in [(1, 3), (2, 4)] {
        let link = Delegation::issue(
            &key(person),
            key(agent).did().clone(),
            Some(key(99).did().clone()),
            Kind::ActsFor,
            Scope::ALL,
            start,
            Some(start + 55000),
        )
        .unwrap();
        let (mut delegate, control) = server.open(agent, vec![link.encode().unwrap()]).await;
        assert!(matches!(control, Control::Welcome { .. }));
        for (nonce, delegated, expected) in [
            (20, false, by_person),
            (21, true, by_delegate),
            (22, false, by_person),
        ] {
            let (writer, other) = if person == 1 {
                (&mut owner, &mut bea)
            } else {
                (&mut bea, &mut owner)
            };
            let socket = if delegated {
                &mut delegate
            } else {
                &mut *writer
            };
            let mut message = unit_event(socket, app, "write", nonce).await;
            message.arguments = arguments(&[(text, Value::text(&"words".into()))].into()).unwrap();
            let frame = invoke(socket, message).await;
            assert!(
                matches!(frame.outcomes[0].kind, Outcome::Committed { .. }),
                "{frame:?}"
            );
            assert_value(
                &rows(writer, app, view, None).await,
                Value::text(&expected.into()),
            );
            assert_value(
                &rows(other, app, view, None).await,
                Value::text(&"claims".into()),
            );
            let authorship = lock.views.active["entry#Page.authorship"];
            let shared = if delegated {
                "shared for"
            } else {
                "shared direct for"
            };
            assert_value(
                &rows(writer, app, authorship, None).await,
                Value::text(&shared.into()),
            );
            for (name, expected) in [("original", "words"), ("derived", "title: words")] {
                use commonfabric_core_kernel::{Atom, PROMPT_RISK};
                use commonfabric_core_protocol::payload::{Edit, decode_projection};
                let id = lock.views.active[&format!("entry#Page.{name}")];
                let shown = rows(other, app, id, None).await;
                assert_value(&shown, Value::text(&expected.into()));
                let edits = decode_projection(&shown, false).unwrap();
                assert!(
                    edits.values().flatten().any(|edit| {
                        let Edit::Update { fields, .. } = edit else {
                            return false;
                        };
                        fields.values().flatten().flat_map(|f| &f.labels).any(|l| {
                            l.confidentiality.contains(&vec![Atom::Caveat {
                                kind: PROMPT_RISK.into(),
                                source: [42; 32],
                            }])
                        })
                    }),
                    "{name}: {edits:?}"
                );
            }
        }
    }
    drop((owner, bea));
    server.stop().await;
}

#[tokio::test]
async fn bound_owner_receives_offline_delivery_and_rebind_survives_restart() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let inbox = Inbox::install(&mut owner, target).await;
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    commit(
        &mut owner,
        target,
        4,
        SpaceVerb::Grant(person(3), Role::Writer),
    )
    .await;
    drop(owner);
    let mut sender = server.socket(2).await;
    assert_eq!(
        result(&invoke(&mut sender, inbox.call(5, "deliver")).await),
        &Value::Unit
    );
    let mut owner = server.socket(1).await;
    inbox.assert_items(&mut owner, None, &["delivered"]).await;
    let summary = rows(&mut owner, inbox.app, inbox.export("summary"), None).await;
    assert_value(&summary, Value::Number(1f64.to_bits()));
    assert_eq!(
        result(&invoke(&mut owner, inbox.call(6, "record")).await),
        &Value::Unit
    );
    let invalid = invoke(&mut owner, inbox.rebind(target, 10, Value::Bool(false))).await;
    assert!(matches!(invalid.outcomes[0].kind, Outcome::Refused { .. }));
    inbox
        .assert_items(&mut owner, None, &["delivered", "recorded"])
        .await;
    let mut next = server.socket(3).await;
    inbox.assert_items(&mut next, None, &[]).await;
    subscribe(&mut owner, inbox.app, inbox.export("items")).await;
    let rebound = invoke(
        &mut owner,
        inbox.rebind(
            target,
            7,
            Value::Record([(1, principal(3)), (2, Value::Int(0))].into()),
        ),
    )
    .await;
    assert_eq!(result(&rebound), &Value::Unit);
    assert_value(&rebound.deltas[0].delta, Value::Array(vec![]));
    inbox
        .assert_items(&mut next, None, &["delivered", "recorded"])
        .await;
    drop(server);
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let mut next = server.socket(3).await;
    inbox.assert_items(&mut owner, None, &[]).await;
    assert!(matches!(
        invoke(&mut owner, inbox.call(8, "record")).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    assert_eq!(
        result(&invoke(&mut next, inbox.call(9, "record")).await),
        &Value::Unit
    );
    inbox
        .assert_items(&mut next, None, &["delivered", "recorded", "recorded"])
        .await;
    drop(server);
}

#[tokio::test]
async fn merge_reports_a_removal_already_committed_on_main_and_continues() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (lock, _) = install(&mut owner, target).await;
    let plan =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let create = instantiate(target, &plan, Default::default());
    let Value::Bytes(instance) = result(&invoke(&mut owner, create).await).clone() else {
        panic!()
    };
    let fork = event(
        target,
        3,
        SpaceVerbId::Branch,
        one(2u64.to_le_bytes()),
        None,
    );
    let Value::Bytes(bytes) = result(&invoke(&mut owner, fork).await).clone() else {
        panic!()
    };
    let branch = u64::from_le_bytes(bytes.as_slice().try_into().unwrap());
    let remove = event(target, 4, SpaceVerbId::Remove, one(instance), None);
    let scoped = ClientMessage::Event(remove.clone())
        .encode_scoped(Some(branch))
        .unwrap();
    let reply = exchange(&mut owner, scoped).await;
    assert_eq!(
        result(&FrameMessage::decode_batch(&reply).unwrap().0),
        &Value::Unit
    );
    let mut edit = options(5, Condition::ExpectedRevision(1));
    edit.branch = Some(branch);
    let (_, reply) = save(&mut owner, target, SOURCE, Some(lock), edit).await;
    assert_eq!(reply.revision, Some(2));
    assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
    let merge = event(target, 6, SpaceVerbId::Merge, one(bytes), None);
    let data = sharded_path(&dir.path().join("directory/data"), target.0);
    assert!(!data.join("cursor").exists());
    let merged = invoke(&mut owner, merge.clone()).await;
    assert_merge(result(&merged), &[Some(ReasonClass::NotFound), None]);
    server.stop().await;

    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    assert_eq!(invoke(&mut owner, merge).await.replies, merged.replies);
    server.stop().await;
    let store = commonfabric_core_store::binding::Store::open(data.join("space.sqlite")).unwrap();
    let space = core::SpaceInstance::open(store, true).unwrap();
    assert_eq!(space.history(PrincipalId(id(1))).unwrap().len(), 6);
}

#[tokio::test]
async fn mixed_merge_recovers_ordered_receipt_after_discard() {
    mixed_merge(false).await;
}

#[tokio::test]
async fn mixed_merge_resumes_after_removal_and_application_batches() {
    mixed_merge(true).await;
}

async fn mixed_merge(interrupt_replay: bool) {
    use commonfabric_core_store::{binding::Store, history::Branch, log::read_batch};

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (saved, _) = save(
        &mut owner,
        target,
        INBOX,
        None,
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let plan =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let inbox = Inbox::bind(&mut owner, target, &plan).await;
    let mut spare = instantiate(target, &plan, [(inbox.input, principal(1))].into());
    spare.client_event_id = vec![3; 32];
    let Value::Bytes(removed) = result(&invoke(&mut owner, spare).await).clone() else {
        panic!()
    };
    let fork = event(
        target,
        4,
        SpaceVerbId::Branch,
        one(3u64.to_le_bytes()),
        None,
    );
    let frame = invoke(&mut owner, fork).await;
    let Value::Bytes(bytes) = result(&frame) else {
        panic!()
    };
    let branch = u64::from_le_bytes(bytes.as_slice().try_into().unwrap());
    let scoped = |m| ClientMessage::Event(m).encode_scoped(Some(branch)).unwrap();
    let remove = event(target, 5, SpaceVerbId::Remove, one(removed.clone()), None);
    let reply = exchange(&mut owner, scoped(remove)).await;
    assert_eq!(
        result(&FrameMessage::decode_batch(&reply).unwrap().0),
        &Value::Unit
    );
    let mut edit = options(6, Condition::ExpectedRevision(1));
    edit.branch = Some(branch);
    let (_, reply) = save(&mut owner, target, INBOX, Some(lock), edit).await;
    assert_eq!(reply.revision, Some(2));
    for m in [inbox.call(7, "deliver"), inbox.call(8, "record")] {
        let reply = exchange(&mut owner, scoped(m)).await;
        assert_eq!(
            result(&FrameMessage::decode_batch(&reply).unwrap().0),
            &Value::Unit
        );
    }
    // The second application event now fails its handler check on main.
    assert_eq!(
        result(&invoke(&mut owner, inbox.rebind(target, 9, principal(3))).await),
        &Value::Unit
    );
    let merge = event(
        target,
        10,
        SpaceVerbId::Merge,
        one(branch.to_le_bytes()),
        None,
    );
    let site = merge.outcome_target().unwrap();
    let data = sharded_path(&dir.path().join("directory/data"), target.0);
    let actor = PrincipalId(id(1));
    let database = data.join("space.sqlite");
    server.stop().await;
    let original_ingresses = {
        let store = Store::open(&database).unwrap();
        Branch::open(&store, actor, branch)
            .unwrap()
            .events()
            .iter()
            .map(|e| e.ingress)
            .collect::<Vec<_>>()
    };
    let server = if interrupt_replay {
        let mut space = core::SpaceInstance::open(Store::open(&database).unwrap(), true).unwrap();
        let session = core::Session {
            principal: actor,
            session_signing_key: [0; 32],
            acts_for: false,
        };
        let stopped = space.merge_branch(session, branch, now() as i64, |input| {
            assert!(matches!(input, core::Replay::Save(_)));
            Err(commonfabric_core_store::binding::Error::CommitOutcomeIndeterminate.into())
        });
        assert!(matches!(stopped, Err(core::AdminError::Store(_))));
        drop(space);
        Server::start(dir.path(), 99).await
    } else {
        Server::start(dir.path(), 99).await
    };
    let digest = content_hash(&[id(1), site, [10; 32]].concat());
    let record = data.join(format!("receipt-{}", hex::encode(digest)));

    let start = now() / 1000 * 1000;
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
    let (mut device, control) = server.open(2, vec![link.encode().unwrap()]).await;
    assert!(matches!(control, Control::Welcome { .. }));
    let first = invoke(&mut device, merge.clone()).await;
    assert_merge(
        result(&first),
        &[None, None, None, Some(ReasonClass::Handler)],
    );
    server.stop().await;
    assert!(!record.exists());
    let ingresses = {
        let store = Store::open(&database).unwrap();
        let ingresses = original_ingresses;
        let mut reader = store.reader().unwrap();
        reader
            .read(|s| {
                let head = s.image_positions()?;
                assert_eq!(head.batch, 10);
                let batch = |n| read_batch(s, head.generation, n).unwrap().unwrap();
                let removal = batch(head.batch - 4);
                let [event] = removal.events.as_slice() else {
                    panic!()
                };
                assert_eq!(
                    &event.target[32..],
                    &(SpaceVerbId::Remove as u32).to_le_bytes()
                );
                assert!(event.outcome.applied());
                assert!(batch(head.batch - 3).is_source_install());
                for (n, name, applied) in [
                    (head.batch - 2, "deliver", true),
                    (head.batch - 1, "record", false),
                ] {
                    let application = batch(n);
                    let [event] = application.events.as_slice() else {
                        panic!()
                    };
                    assert_eq!(&event.target[..32], &inbox.app.1);
                    assert_eq!(event.target[32..], inbox.export(name).to_le_bytes());
                    assert_eq!(event.outcome.applied(), applied);
                }
                Ok(())
            })
            .unwrap();
        let space = core::SpaceInstance::open(store, true).unwrap();
        assert!(space.branches(actor).unwrap().is_empty());
        assert_eq!(space.instances(actor).unwrap().len(), 1);
        ingresses
    };
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let query = OutcomeQuery {
        request_id: 11,
        space_id: target.0,
        target: site,
        client_event_id: [10; 32],
    };
    let answer = exchange(&mut owner, query.encode().unwrap()).await;
    let state = Settled::decode(&answer).unwrap().state;
    let retry = invoke(&mut owner, merge.clone()).await;
    {
        let SettledState::Found(receipt) = state else {
            panic!()
        };
        assert!(!record.with_extension("provenance").exists());
        assert_eq!(retry.replies[0].kind, Outcome::Receipt(Box::new(receipt)));
    }
    assert_merge(
        result(&retry),
        &[None, None, None, Some(ReasonClass::Handler)],
    );
    let Value::Array(entries) = result(&retry) else {
        panic!()
    };
    for (entry, ingress) in entries.iter().zip(ingresses) {
        let Some(Value::Record(fields)) = entry else {
            panic!()
        };
        assert_eq!(fields[&1], Value::Bytes(ingress.to_le_bytes().to_vec()));
    }
    assert_eq!(invoke(&mut owner, merge).await.replies, retry.replies);
    assert_eq!(ids(&rows(&mut owner, target, 9, None).await), [inbox.app.1]);
    assert_eq!(
        result(&invoke(&mut owner, inbox.rebind(target, 12, principal(1))).await),
        &Value::Unit
    );
    inbox.assert_items(&mut owner, None, &["delivered"]).await;
    server.stop().await;
    let space = core::SpaceInstance::open(Store::open(database).unwrap(), true).unwrap();
    assert_eq!(space.history(actor).unwrap().len(), 11);
    assert_eq!(space.lineages(actor).unwrap()[0].revision, 2);
    assert!(space.branches(actor).unwrap().is_empty());
}

/// A write on a branch can need a label class that no row of the space has yet, here for the
/// place of a row in an index. The branch then stores the same row as the main line.
#[tokio::test]
async fn branch_stores_a_new_label_class_of_an_index() {
    use commonfabric_core_ir::plan::{LineageId, RelationId};
    use commonfabric_core_kernel::{Atom, Clearance, IntegrityAtom, Label, make_principal};
    use commonfabric_core_store::{
        binding::Store,
        history::Branch,
        labels::LabelStore,
        schema::{Index, RelationKey},
    };

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"
import {pattern, handler, type PatternState, type Default} from '@commonfabric/pattern-language';
type State = {items: Default<{rank: number; done: boolean}[], []>};
const add = handler<void, State>((_, s) => { s.items.push({rank: 1, done: false}); });
const edit = handler<void, State>((_, s) => {
    const item = s.items.at(0);
    if (item !== undefined) item.done = true;
});
export const List = pattern((s: PatternState<State>) => ({
    // A suffix keeps the ordered index whose visibility the branch must recompute.
    add: add(s), edit: edit(s), last: s.items.toSorted((a,b) => a.rank-b.rank).slice(-1)
}));
"#;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", source)],
        |_| Default::default(),
        false,
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!()
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    invoke_unit(&mut owner, app, "add", 4).await;
    let edit = unit_event(&mut owner, app, "edit", 5).await;
    server.stop().await;

    let database = sharded_path(&dir.path().join("directory/data"), target.0).join("space.sqlite");
    let mut store = Store::open(&database).unwrap();
    let number = lock.relations.active["entry#List.items"];
    let relation = RelationKey {
        lineage: LineageId(hex::decode(&lock.lineage).unwrap().try_into().unwrap()),
        relation: RelationId(number),
    };
    let rank = lock.fields[&number].active["rank"];
    let (batch, mut row) = store
        .read(|s| {
            Ok((
                s.image_positions()?.batch,
                s.scan_relation(relation)?.pop().unwrap(),
            ))
        })
        .unwrap();
    let index = *row
        .visibility
        .keys()
        .find(|i| matches!(i, Index::Declared(_)))
        .unwrap();
    let user = |n| Atom::User(did(&id(n)));
    let authored = Label {
        integrity: vec![IntegrityAtom::AuthoredBy {
            sender: did(&id(1)),
            message_id: None,
        }],
        ..Default::default()
    };
    // Start with a conservative owner-only index. Recomputing its visibility
    // joins existence and rank, dropping the value-bound authorship claim.
    let mut labels = LabelStore::open(&store).unwrap();
    labels
        .write(&mut store, |tx| {
            row.labels.existence = tx.intern_class(authored.clone())?;
            let key = tx.intern_class(Label {
                confidentiality: vec![vec![user(1), user(3)]],
                ..authored
            })?;
            row.field_labels.insert(rank, key);
            row.visibility.insert(Index::Owner, row.labels.existence);
            row.visibility.insert(
                index,
                tx.intern_class(Label {
                    confidentiality: vec![vec![user(1)]],
                    ..Default::default()
                })?,
            );
            tx.upsert_row(relation, &row)
        })
        .unwrap();
    let joined = labels
        .class_shape(row.labels.existence)
        .unwrap()
        .join(labels.class_shape(row.field_labels[&rank]).unwrap());
    assert_eq!(labels.find_class(&joined), None);
    drop(store);

    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let fork = event(
        target,
        6,
        SpaceVerbId::Branch,
        one(batch.to_le_bytes()),
        None,
    );
    let frame = invoke(&mut owner, fork).await;
    let Value::Bytes(bytes) = result(&frame) else {
        panic!()
    };
    let branch = u64::from_le_bytes(bytes.as_slice().try_into().unwrap());
    let request = ClientMessage::Event(edit)
        .encode_scoped(Some(branch))
        .unwrap();
    let (reply, _) = FrameMessage::decode_batch(&exchange(&mut owner, request).await).unwrap();
    assert_eq!(result(&reply), &Value::Unit);
    let edit = unit_event(&mut owner, app, "edit", 7).await;
    assert_eq!(result(&invoke(&mut owner, edit).await), &Value::Unit);
    server.stop().await;

    let store = Store::open(&database).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let main = store.read(|s| s.get(relation, &row.id)).unwrap().unwrap();
    assert_eq!(labels.class_shape(main.visibility[&index]), Some(&joined));
    let actor = PrincipalId(id(1));
    let reopened = Branch::open(&store, actor, branch).unwrap();
    let clearance = Clearance::new(&make_principal(0, &[user(1)]), &[], labels.position(), None);
    let saved = reopened
        .get(&store, actor, &clearance, relation, &row.id)
        .unwrap()
        .unwrap();
    assert_ne!(saved.fields, row.fields);
    assert_eq!(saved.visibility, main.visibility);
    assert_eq!(saved.fields, main.fields);
}

#[tokio::test]
async fn branch_application_replays_in_order_against_the_current_owner() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let inbox = Inbox::install(&mut owner, target).await;
    assert_eq!(
        result(&invoke(&mut owner, inbox.call(3, "deliver")).await),
        &Value::Unit
    );
    let fork = event(
        target,
        4,
        SpaceVerbId::Branch,
        one(3u64.to_le_bytes()),
        None,
    );
    let frame = invoke(&mut owner, fork).await;
    let Value::Bytes(id) = result(&frame) else {
        panic!()
    };
    let branch_id = u64::from_le_bytes(id.as_slice().try_into().unwrap());
    let branch = Some(branch_id);
    let edit = inbox.call(5, "record");
    // The same gesture on main has an independent retry scope.
    assert_eq!(
        result(&invoke(&mut owner, edit.clone()).await),
        &Value::Unit
    );
    inbox
        .assert_items(&mut owner, None, &["delivered", "recorded"])
        .await;
    inbox.assert_items(&mut owner, branch, &["delivered"]).await;
    let view = inbox.export("items");
    let main = rows(&mut owner, inbox.app, view, None).await;
    let request = ClientMessage::decode(&subscription(target.0, inbox.app.1, view)).unwrap();
    let first = exchange(&mut owner, request.encode_scoped(branch).unwrap()).await;
    let ServerMessage::First(first) = ServerMessage::decode(&first).unwrap() else {
        panic!()
    };
    assert_value(
        &first.rows,
        Value::Array(vec![Some(Value::text(&"delivered".into()))]),
    );
    let scoped = |m| ClientMessage::Event(m).encode_scoped(branch).unwrap();
    let (reply, _) =
        FrameMessage::decode_batch(&exchange(&mut owner, scoped(edit.clone())).await).unwrap();
    assert_eq!(result(&reply), &Value::Unit);
    assert_eq!(reply.deltas.len(), 1);
    assert_eq!(reply.deltas[0].sub_id, view);
    assert_value(
        &reply.deltas[0].delta,
        Value::Array(vec![
            Some(Value::text(&"delivered".into())),
            Some(Value::text(&"recorded".into())),
        ]),
    );
    let add = inbox.call(6, "deliver");
    let (reply, _) =
        FrameMessage::decode_batch(&exchange(&mut owner, scoped(add.clone())).await).unwrap();
    assert_eq!(result(&reply), &Value::Unit);
    let mut reader = server.connect(1).await;
    inbox
        .assert_items(&mut reader, branch, &["delivered", "recorded", "delivered"])
        .await;
    assert_eq!(rows(&mut reader, inbox.app, view, None).await, main);
    let query = OutcomeQuery {
        request_id: 9,
        space_id: target.0,
        target: add.outcome_target().unwrap(),
        client_event_id: [6; 32],
    };
    let answer = exchange(&mut reader, query.encode().unwrap()).await;
    assert!(matches!(
        Settled::decode(&answer).unwrap().state,
        SettledState::NotRecorded { .. }
    ));
    assert_eq!(
        result(
            &invoke(
                &mut reader,
                inbox.rebind(
                    target,
                    7,
                    Value::Record([(1, principal(3)), (2, Value::Int(0))].into())
                )
            )
            .await
        ),
        &Value::Unit
    );
    inbox.assert_items(&mut reader, None, &[]).await;
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let (retry, _) = FrameMessage::decode_batch(&exchange(&mut owner, scoped(add)).await).unwrap();
    assert_eq!(retry.replies, reply.replies);
    let merge = event(
        target,
        8,
        SpaceVerbId::Merge,
        one(branch_id.to_le_bytes()),
        None,
    );
    let (last, _) =
        FrameMessage::decode_batch(&exchange(&mut owner, scoped(inbox.call(9, "record"))).await)
            .unwrap();
    assert_eq!(result(&last), &Value::Unit);
    let merged = invoke(&mut owner, merge.clone()).await;
    assert_merge(
        result(&merged),
        &[Some(ReasonClass::Handler), None, Some(ReasonClass::Handler)],
    );
    assert_eq!(invoke(&mut owner, merge).await.replies, merged.replies);
    assert!(matches!(
        read(&mut owner, inbox.app, view, vec![], branch).await,
        ServerMessage::Refusal(_)
    ));
    inbox.assert_items(&mut owner, None, &[]).await;
    assert_eq!(
        result(&invoke(&mut owner, inbox.rebind(target, 10, principal(1))).await),
        &Value::Unit
    );
    inbox
        .assert_items(&mut owner, None, &["delivered", "recorded", "delivered"])
        .await;
    server.stop().await;
}

#[test]
fn a_template_query_requires_its_view_template_and_export_reservations() {
    use commonfabric_core_compiler::{CompileRequest, CompileResponse, compile_in_process};
    use commonfabric_core_verify::upgrade::{
        LockUpgradeInput, UpgradeCheckInput, UpgradeRejection, verify_upgrade,
    };

    let source = r#"
import {pattern, type PatternState, UI} from '@commonfabric/pattern-language';
export const Page = pattern((s: PatternState<{}>) => ({[UI]: <p>Hello</p>}));
"#;
    let compiled = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: commonfabric_core_compiler::LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(plan),
        ..
    } = compiled
    else {
        panic!("{compiled:?}")
    };
    let executable = commonfabric_core_ir::plan::decode_executable(&plan.plan_bytes).unwrap();
    let verified = commonfabric_core_verify::verify_plan(&executable).unwrap();
    let check = |lock: &commonfabric_core_compiler::PlanLock| {
        let snapshot = lock.upgrade_snapshot().unwrap();
        verify_upgrade(&UpgradeCheckInput::new(
            &verified,
            &verified,
            LockUpgradeInput {
                current: &snapshot,
                candidate: &snapshot,
            },
        ))
    };
    check(&plan.updated_lock).unwrap();
    for scope in ["views", "templates", "exports"] {
        let mut lock = plan.updated_lock.clone();
        let namespace = match scope {
            "views" => &mut lock.views,
            "templates" => &mut lock.templates,
            _ => &mut lock.exports,
        };
        let id = namespace.active.values_mut().next().unwrap();
        *id = id.wrapping_add(1);
        assert_eq!(check(&lock), Err(UpgradeRejection::InvalidLock), "{scope}");
    }
}

#[tokio::test]
async fn sender_annotated_home_releases_offline_offers_and_spaces_only_to_the_bound_owner() {
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_store::binding::Store;

    let source = include_str!("../../../../patterns/system/home-protocols/main.tsx");
    let source=source.replace("const deliverOffer = handler<\n  { targetSpace: string; invitationId: string; note: string },","import type {AdmitsSender} from '@commonfabric/pattern-language';\nconst deliverOffer = handler<\n  AdmitsSender<{ targetSpace: string; invitationId: string; note: string }>,");
    let shipped = include_bytes!("../../../../patterns/system/home-protocols/root.lock");
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (saved, options) = save(
        &mut owner,
        target,
        &source,
        Some(shipped.to_vec()),
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted {
        lock, plan_hash, ..
    } = saved
    else {
        panic!("{saved:?} {options:?}")
    };
    assert_eq!(options.revision, Some(1));
    assert_eq!(lock, shipped);
    let lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let home = Inbox::bind(&mut owner, target, &lock).await;
    assert_eq!(home.description.plan_hash.0, plan_hash);
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    commit(
        &mut owner,
        target,
        4,
        SpaceVerb::Grant(person(3), Role::Owner),
    )
    .await;
    drop(owner);

    let text = |s: &str| Value::text(&s.into());
    // Handler arguments have zero-based field IDs in lexical name order.
    let call = |n, name, fields: &[&str]| {
        let mut message = home.call(n, name);
        message.arguments = arguments(
            &fields
                .iter()
                .enumerate()
                .map(|(i, v)| (i as u32, text(v)))
                .collect(),
        )
        .unwrap();
        message
    };
    let record = |n| {
        call(
            n,
            "recordSpace",
            &["writer", "cf://example/root", "garden", "Garden"],
        )
    };
    let mut sender = server.connect(2).await;
    let offer = call(5, "deliverOffer", &["invite-1", "Join me", "garden"]);
    assert_eq!(result(&invoke(&mut sender, offer).await), &Value::Unit);
    assert!(matches!(
        invoke(&mut sender, record(6)).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));

    let mut owner = server.connect(1).await;
    let summary = home.export("inboxSummary");
    let offers = home.export("activeOffers");
    let spaces = home.export("spaces");
    assert_value(
        &rows(&mut owner, home.app, summary, None).await,
        Value::Number(1f64.to_bits()),
    );
    let pending = rows(&mut owner, home.app, offers, None).await;
    assert_eq!(result(&invoke(&mut owner, record(7)).await), &Value::Unit);
    let recorded = rows(&mut owner, home.app, spaces, None).await;

    let mut next = server.connect(3).await;
    assert!(matches!(
        invoke(&mut next, record(8)).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    assert_eq!(
        result(&invoke(&mut owner, home.rebind(target, 9, principal(3))).await),
        &Value::Unit
    );
    assert_value(
        &rows(&mut owner, home.app, summary, None).await,
        Value::Number(0),
    );
    assert_eq!(rows(&mut next, home.app, offers, None).await, pending);
    server.stop().await;

    // Both collection exports carry row references. Match each released
    // identity to its persisted record, including the authenticated issuer.
    let data = sharded_path(&dir.path().join("directory/data"), target.0);
    let store = Store::open(data.join("space.sqlite")).unwrap();
    let check = |name: &str, released: &[u8], expected: &[(&str, Value)]| {
        let number = lock.relations.active[name];
        let key = commonfabric_core_store::schema::RelationKey {
            lineage: home.description.lineage,
            relation: commonfabric_core_ir::plan::RelationId(number),
        };
        let rows = store
            .reader()
            .unwrap()
            .read(|s| s.scan_relation(key))
            .unwrap();
        assert_eq!(rows.len(), 1);
        assert!(released.windows(32).any(|id| id == rows[0].id));
        for (name, value) in expected {
            let field = lock.fields[&number].active[*name];
            assert_eq!(&rows[0].fields[&field], value);
        }
    };
    check(
        "entry#Home.offers",
        &pending,
        &[
            ("fromPrincipal", Value::Opaque(did(&id(2)).into_bytes())),
            ("invitationId", text("invite-1")),
            ("note", text("Join me")),
            ("status", text("pending")),
            ("targetSpace", text("garden")),
        ],
    );
    check(
        "entry#Home.spaces",
        &recorded,
        &[
            ("title", text("Garden")),
            ("spaceId", text("garden")),
            ("role", text("writer")),
        ],
    );
    store.park().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut next = server.connect(3).await;
    assert!(matches!(
        invoke(&mut owner, record(10)).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    assert_eq!(rows(&mut next, home.app, offers, None).await, pending);
    assert_eq!(rows(&mut next, home.app, spaces, None).await, recorded);
    assert_eq!(result(&invoke(&mut next, record(11)).await), &Value::Unit);
    server.stop().await;
}

fn assert_merge(value: &Value, reasons: &[Option<ReasonClass>]) {
    let Value::Array(outcomes) = value else {
        panic!("{value:?}")
    };
    assert_eq!(outcomes.len(), reasons.len());
    for (entry, reason) in outcomes.iter().zip(reasons) {
        let Some(Value::Record(fields)) = entry else {
            panic!("{entry:?}")
        };
        assert!(matches!(&fields[&1], Value::Bytes(v) if v.len() == 8));
        let status = if reason.is_some() {
            "refused"
        } else {
            "committed"
        };
        assert_eq!(fields[&2], Value::text(&status.into()), "{value:?}");
        assert_eq!(
            fields.get(&3).cloned(),
            reason.map(|r| Value::Enum(r.code().into()))
        );
    }
}

/// T-CONN-13 exercises the shipping entry point and its actual configuration.
#[tokio::test]
async fn t_conn_13_one_form() {
    use serde_json::json;
    use std::{
        io::{BufRead, BufReader},
        process::{Child, Command, Stdio},
    };
    struct Process(Child);
    impl Drop for Process {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let data = dir.path();
    let public = data.join("public");
    fs::create_dir(&public).unwrap();
    let file = data.join("server.json");
    let seed = data.join("seed");
    fs::write(&seed, [99; 32]).unwrap();
    let config = json!({"listen":"127.0.0.1:0","static_dir":public,"data_dir":data});
    fs::write(
        data.join("creation.json"),
        json!({"creators":{(did(&id(1))):4},"invitation_lifetime_ms":60000}).to_string(),
    )
    .unwrap();
    let command = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"));
        cmd.arg("--compile-mode")
            .arg("in-process")
            .arg(&file)
            .env_remove("CF_SIGNING_SEED_FILE");
        cmd
    };
    for field in [
        "principals",
        "members",
        "owners",
        "pattern_owners",
        "roles",
        "spaces",
        "space",
        "plans",
        "plans_dir",
        "root",
        "instances",
        "root_instances",
        "home_plan_hash",
    ] {
        let mut invalid = config.clone();
        invalid[field] = json!([]);
        fs::write(&file, invalid.to_string()).unwrap();
        let out = command().output().unwrap();
        assert!(!out.status.success());
        assert!(
            String::from_utf8_lossy(&out.stderr).contains("unknown field"),
            "{field}"
        );
    }
    fs::write(&file, config.to_string()).unwrap();
    let out = command().output().unwrap();
    assert!(!out.status.success());
    assert!(String::from_utf8_lossy(&out.stderr).contains("CF_SIGNING_SEED_FILE"));
    let mut child = Process(
        command()
            .env("CF_SIGNING_SEED_FILE", seed)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut log = BufReader::new(child.0.stderr.take().unwrap());
    let mut line = String::new();
    log.read_line(&mut line).unwrap();
    let addr: SocketAddr = line
        .trim()
        .strip_prefix("Compiled-row server listening on ")
        .unwrap_or_else(|| panic!("{line}"))
        .parse()
        .unwrap();
    let health = socket::get(addr, "/health").await;
    assert_eq!(health.0, 200);
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&health.1).unwrap(),
        serde_json::json!({"status": "ready", "spaces": {"waiting": 0, "damaged": 0}})
    );
    assert_eq!(socket::get(addr, "/.well-known/cf-server").await.0, 200);
    let (mut owner, Control::Welcome { .. }) = open_at(addr, 1, vec![], None).await else {
        panic!()
    };
    let (mut guest, Control::Welcome { .. }) = open_at(addr, 3, vec![], None).await else {
        panic!()
    };
    assert!(matches!(
        Created::decode(&exchange(&mut guest, genesis(9, 3, 1).encode().unwrap()).await)
            .unwrap()
            .result,
        CreateResult::Refused
    ));
    create(&mut owner, &genesis(1, 1, 7)).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let invitation = [7; 16];
    let gift = SpaceVerb::Invite(core::Invite {
        id: invitation,
        role: Role::Reader,
        addressee: Some(PrincipalId(id(3))),
        max_uses: 1,
        expires_at_ms: now() as i64 + 50000,
        note: "Join",
        space_name: None,
        inviter_name: None,
        secret: None,
    });
    let challenge = nonce(&mut owner, target.0, gift.id()).await;
    let proof = evidence(1, target.0, gift.id(), &gift.arguments(), challenge);
    let issue = event(
        target,
        2,
        gift.id(),
        invitation_arguments(gift).unwrap(),
        Some(proof),
    );
    assert_eq!(result(&invoke(&mut owner, issue).await), &Value::Unit);
    let redeem = event(target, 3, SpaceVerbId::Redeem, one(invitation), None);
    assert!(matches!(
        result(&invoke(&mut guest, redeem).await),
        Value::Record(_)
    ));
    subscribe(&mut guest, target, 1).await;
    let shared = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    commit(
        &mut owner,
        shared,
        4,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    assert!(matches!(
        read(&mut guest, shared, 2, vec![], None).await,
        ServerMessage::First(_)
    ));
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Some(key(99).did().clone()),
        Kind::Represents,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let scope = Scope {
        role: Ceiling::Reader,
        ..Scope::ALL
    };
    let (mut device, Control::Welcome { .. }) = open_at(
        addr,
        2,
        vec![link.encode().unwrap()],
        Some(scope.encode().unwrap()),
    )
    .await
    else {
        panic!()
    };
    subscribe(&mut device, target, 1).await;
    let (lock, hash) = install(&mut owner, target).await;
    // Reserve the lineage in a new genesis before that space has any plan.
    let known: commonfabric_core_compiler::PlanLock = serde_json::from_slice(&lock).unwrap();
    let lineage: [u8; 32] = hex::decode(known.lineage).unwrap().try_into().unwrap();
    let mut new = genesis(12, 1, 9);
    new.genesis.root = Some(commonfabric_core_ir::plan::LineageId(lineage));
    new.genesis.sign(&key(12)).unwrap();
    let app = (id(12), create(&mut owner, &new).await);
    let (saved, _) = save(
        &mut owner,
        app,
        SOURCE,
        Some(lock),
        options(1, Condition::First),
    )
    .await;
    assert!(matches!(saved,SaveResult::Accepted{plan_hash,..} if plan_hash==hash));
    let inputs = arguments(
        &[
            (1, Value::Bytes(lineage.to_vec())),
            (2, Value::Record(Default::default())),
            (3, Value::Bool(true)),
        ]
        .into(),
    )
    .unwrap();
    let instantiated = invoke(
        &mut owner,
        event(app, 2, SpaceVerbId::Instantiate, inputs, None),
    )
    .await;
    assert!(matches!(result(&instantiated),Value::Bytes(instance) if instance.len()==32));
    assert_eq!(socket::get(addr, "/health").await, health);
    fs::write(
        public.join(format!("{}.plan", socket::hex(&hash))),
        b"private",
    )
    .unwrap();
    for path in [
        "/api/bootstrap",
        "/api/members",
        "/api/delegations",
        "/api/revocations",
        "/api/rows",
        "/dev/sign",
        &format!("/plans/{}.plan", socket::hex(&hash)),
        &format!("/{}.plan", socket::hex(&hash)),
        &format!("/spaces/{}/api/bootstrap", socket::hex(&target.0)),
    ] {
        assert_ne!(socket::get(addr, path).await.0, 200, "{path}");
    }

    let space = socket::hex(&target.0);
    let member = socket::hex(&id(3));
    for (method, path) in [
        ("DELETE", format!("/exports/{space}/members/{member}")),
        ("DELETE", format!("/exports/{space}/grants/{member}")),
        ("POST", format!("/peers/{member}/revocations/1")),
        ("POST", format!("/spaces/{space}/peers/{member}/stage")),
    ] {
        assert!(matches!(
            socket::request(addr, method, &path, None).await.0,
            404 | 405
        ));
    }
    assert!(matches!(
        read(&mut guest, target, 2, vec![], None).await,
        ServerMessage::First(_)
    ));
    #[cfg(unix)]
    {
        let mut changed = config;
        changed["features"] = json!({"offers":["base","next"],"requires":["base","next"]});
        fs::write(&file, changed.to_string()).unwrap();
        assert!(
            Command::new("kill")
                .args(["-HUP", &child.0.id().to_string()])
                .status()
                .unwrap()
                .success()
        );
        assert!(matches!(
            Control::decode(&receive(&mut device).await),
            Some(Control::Closing {
                reason: commonfabric_core_abi::session::Closing::Features,
                ..
            })
        ));
    }
}

struct Binary(std::process::Child, SocketAddr);

impl Drop for Binary {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[path = "support/multiplex.rs"]
mod multiplex;
#[path = "support/observations.rs"]
mod observations;

impl Binary {
    fn launch(data: &Path, settings: serde_json::Value) -> Self {
        Self::configured(data, settings, serde_json::json!({}))
    }
    fn configured(
        data: &Path,
        mut settings: serde_json::Value,
        mut config: serde_json::Value,
    ) -> Self {
        use std::{
            io::{BufRead, BufReader},
            process::{Command, Stdio},
        };
        let public = data.join("public");
        fs::create_dir_all(&public).unwrap();
        let seed = data.join("seed");
        fs::write(&seed, [99; 32]).unwrap();
        let file = data.join("server.json");
        config["listen"] = "127.0.0.1:0".into();
        config["static_dir"] = serde_json::json!(public);
        config["data_dir"] = serde_json::json!(data);
        fs::write(&file, config.to_string()).unwrap();
        if settings.get("creators").is_none() {
            settings["creators"] = serde_json::json!({(did(&id(1))):3});
        }
        settings["invitation_lifetime_ms"] = 60000.into();
        fs::write(data.join("creation.json"), settings.to_string()).unwrap();
        let mut command = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"));
        if data.join("work.jsonl").exists() {
            command.env("CF_WORK_LOG", data.join("work.jsonl"));
        }
        let mut child = command
            .args(["--compile-mode", "in-process"])
            .arg(file)
            .env("CF_SIGNING_SEED_FILE", seed)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        let mut stream = BufReader::new(child.stderr.take().unwrap());
        for key in ["invitation_by_secret", "sender_role"] {
            if settings.get(key).is_some() {
                stream.read_line(&mut line).unwrap();
                assert!(
                    line.starts_with(&format!("The server ignores {key}.")),
                    "{line}"
                );
                line.clear();
            }
        }
        stream.read_line(&mut line).unwrap();
        std::thread::spawn(move || std::io::copy(&mut stream, &mut std::io::stderr()));
        let addr = line
            .trim()
            .strip_prefix("Compiled-row server listening on ")
            .unwrap_or_else(|| panic!("{line}"))
            .parse()
            .unwrap();
        Self(child, addr)
    }
    async fn socket(&self, n: u8) -> Socket {
        let (socket, control) = open_at(self.1, n, vec![], None).await;
        assert!(matches!(control, Control::Welcome { .. }));
        socket
    }
}

async fn lookup_address(s: &mut Socket, address: String) -> Resolved {
    let request = Resolve {
        request_id: 5,
        address,
    }
    .encode()
    .unwrap();
    ResolvedMessage::decode(&exchange(s, request).await)
        .unwrap()
        .result
}

#[test]
fn t_share_10_creation_policy_accepts_zero_and_rejects_invalid_sender_bounds() {
    use serde_json::json;

    let policy: CreationPolicy = serde_json::from_value(json!({
        "sender_rows":0, "sender_rows_per_principal":0,
        "sender_bytes":0, "sender_bytes_per_principal":0,
    }))
    .unwrap();
    assert_eq!(policy.sender_rows, Some(0));
    assert_eq!(policy.sender_rows_per_principal, Some(0));
    assert_eq!(policy.sender_bytes, Some(0));
    assert_eq!(policy.sender_bytes_per_principal, Some(0));
    for key in [
        "sender_rows",
        "sender_rows_per_principal",
        "sender_bytes",
        "sender_bytes_per_principal",
    ] {
        for invalid in [json!(-1), json!(0.5), json!("64")] {
            assert!(serde_json::from_value::<CreationPolicy>(json!({(key):invalid})).is_err());
        }
    }
}

#[tokio::test]
async fn t_share_10_sender_storage_survives_restart_and_owner_pruning_returns_capacity() {
    use serde_json::json;

    // A constant payload larger than the blob threshold makes the byte
    // limit independent of request size and physical blob deduplication.
    let source = r#"
import {pattern, handler, type PatternState, type Default, type Principal,
  type AdmitsSender} from '@commonfabric/pattern-language';
type State = {owner:Principal; items:Default<{title:string}[],[]>};
const deliver = handler<AdmitsSender<{}>,State>((_,s)=>{s.items.push({title:"FIRST"});});
const other = handler<AdmitsSender<{}>,State>((_,s)=>{s.items.push({title:"SECOND"});});
const prune = handler<{},State>((_,s)=>{
  for (const item of s.items.filter((item)=>item.title==="FIRST")) s.items.remove(item);
});
const record = handler<{},State>((_,s)=>{s.items.push({title:"recorded"});});
export const Inbox = pattern((s:PatternState<State>,{viewer})=>{
  const items = s.items.filter((_)=>viewer===s.owner);
  return {summary:items.length,deliver:deliver(s),other:other(s),prune:prune(s),record:record(s)};
});
"#
    .replace("FIRST", &"a".repeat(1024))
    .replace("SECOND", &"b".repeat(1024));
    let budget = |frame: FrameMessage| {
        assert!(
            matches!(&frame.replies[0].kind, Outcome::Receipt(r)
            if matches!(&r.disposition, Disposition::Refused {reason} if reason.class()==ReasonClass::Budget)),
            "{frame:?}"
        );
    };
    let accepted = |frame: FrameMessage| assert_eq!(result(&frame), &Value::Unit);
    for policy in [
        json!({"sender_rows_per_principal":2,"sender_rows":3}),
        json!({"sender_bytes_per_principal":2500,"sender_bytes":3700}),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let server = Binary::launch(dir.path(), policy.clone());
        let mut owner = server.socket(1).await;
        let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        let app = Inbox::install_source(&mut owner, target, &source).await;
        for n in [2, 3] {
            commit(
                &mut owner,
                target,
                n + 2,
                SpaceVerb::Grant(person(n), Role::Sender),
            )
            .await;
        }
        let mut first = server.socket(2).await;
        let mut second = server.socket(3).await;
        accepted(invoke(&mut first, app.call(10, "deliver")).await);
        accepted(invoke(&mut first, app.call(11, "deliver")).await);
        budget(invoke(&mut first, app.call(12, "deliver")).await);
        accepted(invoke(&mut second, app.call(13, "other")).await);
        budget(invoke(&mut second, app.call(14, "other")).await);
        accepted(invoke(&mut owner, app.call(15, "record")).await);
        drop(server);

        let server = Binary::launch(dir.path(), policy);
        let mut owner = server.socket(1).await;
        let mut first = server.socket(2).await;
        let mut second = server.socket(3).await;
        budget(invoke(&mut second, app.call(16, "other")).await);
        let summary = rows(&mut owner, app.app, app.export("summary"), None).await;
        assert_value(&summary, Value::Number(4f64.to_bits()));
        accepted(invoke(&mut owner, app.call(17, "prune")).await);
        accepted(invoke(&mut first, app.call(18, "deliver")).await);
        accepted(invoke(&mut second, app.call(19, "other")).await);
        budget(invoke(&mut first, app.call(20, "deliver")).await);
        accepted(invoke(&mut owner, app.call(21, "deliver")).await);
        let summary = rows(&mut owner, app.app, app.export("summary"), None).await;
        assert_value(&summary, Value::Number(5f64.to_bits()));
    }
}

#[tokio::test]
async fn binary_names_rows_sender_admission_and_delivery() {
    use commonfabric_core_abi::resolve::Kind as ResolvedKind;
    use commonfabric_core_address::{Address, Entity, parse_strict};
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), json!({"sender_rate":1,"clock_lead_ms":1000}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let app = Inbox::install(&mut owner, target).await;
    assert_eq!(
        app.description
            .exports
            .iter()
            .find(|e| e.name == "deliver")
            .unwrap()
            .description
            .as_deref(),
        Some("Deliver an item.")
    );
    let address = |entity, tokens: Vec<String>| {
        Address::new(
            parse_strict(&format!("cf://{}", server.1))
                .unwrap()
                .authority()
                .clone(),
            Some(did(&target.0)),
            Some(entity),
            tokens,
        )
        .unwrap()
        .to_string()
    };
    let named = Entity::Name("inbox".into());
    let name = Value::text(&"inbox".into());
    let bind = event(
        target,
        6,
        SpaceVerbId::Name,
        arguments(&[(1, name.clone()), (2, Value::Bytes(app.app.1.to_vec()))].into()).unwrap(),
        None,
    );
    let first = invoke(&mut owner, bind.clone()).await;
    assert_eq!(result(&first), &Value::Unit);
    assert_eq!(first.replies, invoke(&mut owner, bind).await.replies);
    assert!(
        matches!(lookup_address(&mut owner,address(named.clone(),vec![])).await,Resolved::Found{entity,..} if entity==app.app.1)
    );
    assert_eq!(ids(&rows(&mut owner, target, 12, None).await).len(), 1);
    let unname = event(
        target,
        7,
        SpaceVerbId::Unname,
        arguments(&[(1, name)].into()).unwrap(),
        None,
    );
    assert_eq!(result(&invoke(&mut owner, unname).await), &Value::Unit);
    assert_eq!(
        lookup_address(&mut owner, address(named, vec![])).await,
        Resolved::NotFound
    );
    for created in [1., now() as f64 + 120000.] {
        let mut old = app.call(9, "deliver");
        old.created_at_ms = created;
        assert!(
            matches!(&invoke(&mut owner,old).await.replies[0].kind,Outcome::Rejected{reason} if reason.class()==ReasonClass::Expired)
        );
    }
    let accepted = invoke(&mut owner, app.call(9, "deliver")).await;
    let Outcome::Receipt(receipt) = &accepted.replies[0].kind else {
        panic!("{accepted:?}")
    };
    let Disposition::Committed { minted, .. } = &receipt.disposition else {
        panic!("{receipt:?}")
    };
    let row = minted[0].id;
    assert!(matches!(
        lookup_address(&mut owner, address(Entity::Row(row), vec![])).await,
        Resolved::Found {
            kind: ResolvedKind::OwnedRow { .. },
            ..
        }
    ));
    let field = lookup_address(&mut owner, address(Entity::Row(row), vec!["title".into()])).await;
    assert!(
        matches!(
            field,
            Resolved::Found {
                kind: ResolvedKind::Field { .. },
                ..
            }
        ),
        "{field:?}"
    );
    let mut params = one(row);
    params.drain(4..8);
    let ServerMessage::First(f) = read(&mut owner, target, 13, params, None).await else {
        panic!()
    };
    assert_eq!(ids(&f.rows), [row]);
    commit(
        &mut owner,
        target,
        10,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    let mut sender = server.socket(2).await;
    let me = rows(&mut sender, target, 1, None).await;
    let send = app.call(11, "deliver");
    assert_eq!(
        result(&invoke(&mut sender, send.clone()).await),
        &Value::Unit
    );
    // A pair can straddle the per-second quota boundary.
    let mut limited = false;
    for n in 12..=14 {
        if matches!(
            invoke(&mut sender, app.call(n, "deliver")).await.outcomes[0].kind,
            Outcome::Busy { .. }
        ) {
            limited = true;
            break;
        }
    }
    assert!(limited);
    assert_eq!(
        result(&invoke(&mut owner, app.call(12, "deliver")).await),
        &Value::Unit
    );
    let site = send.outcome_target().unwrap();
    let query = OutcomeQuery {
        request_id: 9,
        space_id: target.0,
        target: site,
        client_event_id: [11; 32],
    }
    .encode()
    .unwrap();
    assert!(matches!(
        Settled::decode(&exchange(&mut sender, query.clone()).await)
            .unwrap()
            .state,
        SettledState::Found(_)
    ));
    drop(server);
    let data = sharded_path(&dir.path().join("spaces/data"), target.0);
    for file in fs::read_dir(&data).unwrap() {
        let name = file.unwrap().file_name();
        assert!(
            matches!(
                name.to_str().unwrap(),
                "space.sqlite" | "space.sqlite-wal" | "space.sqlite-shm" | "space.sqlite-synced"
            ),
            "{name:?}"
        );
    }
    let store = commonfabric_core_store::binding::Store::open(data.join("space.sqlite")).unwrap();
    let entry = store
        .members()
        .me(PrincipalId(id(2)))
        .unwrap()
        .personal
        .unwrap()
        .id;
    assert!(me.windows(16).any(|v| v == entry));
    store.park().unwrap();
    let server = Binary::launch(dir.path(), json!({}));
    let mut sender = server.socket(2).await;
    assert_eq!(rows(&mut sender, target, 1, None).await, me);
    let settled = Settled::decode(&exchange(&mut sender, query).await).unwrap();
    assert!(matches!(
        &settled.state,
        SettledState::Found(call::Outcome {
            not_kept,
            observation: Some(_),
            disposition: Disposition::Committed {
                result: Shown::Value(Value::Unit),
                ..
            },
            ..
        }) if not_kept.is_empty()
    ));
    let denied = invoke(&mut sender, app.call(13, "record")).await;
    assert!(
        matches!(&denied.replies[0].kind,Outcome::Rejected{reason} if reason.class()==ReasonClass::NotFound)
    );
}

#[tokio::test]
async fn binary_issues_no_challenge_for_an_ordinary_export() {
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let app = Inbox::install(&mut owner, target).await;
    let verb = app.export("deliver");
    let mut request = review(target.0, SpaceVerbId::Grant);
    request[6..10].copy_from_slice(&96u32.to_le_bytes());
    request[10..14].copy_from_slice(&4u32.to_le_bytes());
    request[65..69].copy_from_slice(&verb.to_le_bytes());
    request.extend([4, 32, 0, 0, 0]);
    request.extend(app.app.1);
    assert!(matches!(
        ServerMessage::decode(&exchange(&mut owner, request).await).unwrap(),
        ServerMessage::Refusal(_)
    ));
}

#[tokio::test]
async fn binary_t_share_5_preview_and_redeem_retain_only_the_digest() {
    use commonfabric_core_store::{
        binding::Store,
        invitations::digest,
        log::{read_batch, rebuild_at_batch},
    };
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let settings = json!({"invitation_by_secret":false,"sender_role":false,"preview_rate":1});
    let server = Binary::launch(dir.path(), settings.clone());
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let secret = [88; 32];
    let invitation = [12; 16];
    let gift = SpaceVerb::Invite(core::Invite {
        id: invitation,
        role: Role::Reader,
        addressee: None,
        secret: Some(&secret),
        max_uses: 3,
        expires_at_ms: now() as i64 + 50000,
        note: "Join",
        space_name: Some("Open space"),
        inviter_name: Some("Jules"),
    });
    let challenge = nonce(&mut owner, target.0, gift.id()).await;
    let proof = evidence(1, target.0, gift.id(), &gift.arguments(), challenge);
    let issue = event(
        target,
        10,
        gift.id(),
        invitation_arguments(gift).unwrap(),
        Some(proof),
    );
    assert_eq!(result(&invoke(&mut owner, issue).await), &Value::Unit);
    let mut guest = server.socket(2).await;
    let mut params = 2u32.to_le_bytes().to_vec();
    for bytes in [&invitation[..], &secret[..]] {
        params.push(5);
        params.extend((bytes.len() as u32).to_le_bytes());
        params.extend(bytes);
    }
    assert!(matches!(
        read(&mut guest, target, 5, params.clone(), None).await,
        ServerMessage::First(_)
    ));
    let mut limited = false;
    for _ in 0..3 {
        if matches!(
            read(&mut guest, target, 5, params.clone(), None).await,
            ServerMessage::Refusal(RefusalMessage {
                reason: Refusal::Busy { .. },
                ..
            })
        ) {
            limited = true;
            break;
        }
    }
    assert!(limited);
    let redeem = |n, bytes: &[u8]| {
        event(
            target,
            n,
            SpaceVerbId::Redeem,
            invitation_arguments(SpaceVerb::Redeem(invitation, Some(bytes))).unwrap(),
            None,
        )
    };
    let original = redeem(11, &secret);
    let committed = invoke(&mut guest, original.clone()).await;
    assert!(matches!(result(&committed), Value::Record(_)));
    drop(server);
    let database = sharded_path(&dir.path().join("spaces/data"), target.0).join("space.sqlite");
    let store = Store::open(&database).unwrap();
    let logged = digest(target.0, invitation, &secret);
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let head = snapshot.image_positions()?;
            for n in 1..=head.batch {
                let record = read_batch(snapshot, head.generation, n)?.unwrap();
                for event in record.events {
                    assert!(
                        event
                            .arguments
                            .iter()
                            .all(|a| !a.value.windows(32).any(|w| w == secret))
                    );
                    if n == head.batch {
                        assert_eq!(event.arguments[0].value, logged)
                    }
                }
            }
            rebuild_at_batch(snapshot, head.generation, 0, &[])?;
            Ok(())
        })
        .unwrap();
    store.park().unwrap();
    assert!(!fs::read(database).unwrap().windows(32).any(|w| w == secret));
    let server = Binary::launch(dir.path(), settings);
    let mut guest = server.socket(2).await;
    assert_eq!(
        result(&invoke(&mut guest, original).await),
        result(&committed)
    );
    let mut stranger = server.socket(3).await;
    let miss = invoke(&mut stranger, redeem(11, &logged)).await;
    assert!(
        matches!(
            miss.outcomes[0].kind,
            Outcome::Refused { .. } | Outcome::Rejected { .. }
        ),
        "{miss:?}"
    );
    drop(server);
    let server = Binary::launch(dir.path(), json!({}));
    let mut stranger = server.socket(3).await;
    let joined = invoke(&mut stranger, redeem(12, &secret)).await;
    assert!(matches!(result(&joined), Value::Record(_)));
    let mut malformed = review(target.0, SpaceVerbId::Grant);
    malformed.pop();
    let closing = exchange(&mut stranger, malformed).await;
    assert_eq!(closing[5], 19);
    assert_eq!(closing.last(), Some(&4));
}

#[tokio::test]
async fn binary_source_and_previous_verb_without_live_demand() {
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let (initial, _) = save(
        &mut owner,
        target,
        INBOX,
        None,
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted {
        lock, plan_hash, ..
    } = initial
    else {
        panic!("{initial:?}")
    };
    let request = SourceMessage::FetchSource {
        request_id: 9,
        space: target.0.to_vec(),
        plan_hash,
    }
    .encode()
    .unwrap();
    let (
        SourceMessage::SourceReply {
            result: commonfabric_core_abi::source::SourceResult::Found { bundle, .. },
            ..
        },
        reply,
    ) = SourceMessage::decode_with(&exchange(&mut owner, request).await).unwrap()
    else {
        panic!()
    };
    assert_eq!(reply.revision, Some(1));
    assert_eq!(bundle.modules["main.tsx"], INBOX);
    let installed =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let app = Inbox::bind(&mut owner, target, &installed).await;
    let stale = app.call(7, "deliver");
    let changed = INBOX.replace("delivered", "updated");
    let (result2, _) = save(
        &mut owner,
        target,
        &changed,
        Some(lock),
        options(5, Condition::ExpectedRevision(1)),
    )
    .await;
    assert!(
        matches!(result2,SaveResult::Accepted{plan_hash:new,..} if new!=plan_hash),
        "{result2:?}"
    );
    assert_eq!(result(&invoke(&mut owner, stale).await), &Value::Unit);
    app.assert_items(&mut owner, None, &["updated"]).await;
    let undo = event(target, 8, SpaceVerbId::Undo, one([7; 32]), None);
    let undone = invoke(&mut owner, undo.clone()).await;
    assert!(
        matches!(result(&undone),Value::Record(fields) if matches!(&fields[&2],Value::Array(restored) if !restored.is_empty()) && fields[&3]==Value::Array(vec![]))
    );
    assert_eq!(undone.replies, invoke(&mut owner, undo).await.replies);
    let remove = event(target, 9, SpaceVerbId::Remove, one(app.app.1), None);
    assert_eq!(result(&invoke(&mut owner, remove).await), &Value::Unit);
    let forget = event(
        target,
        10,
        SpaceVerbId::Forget,
        one(hex::decode(installed.lineage).unwrap()),
        None,
    );
    assert_eq!(
        result(&invoke(&mut owner, forget.clone()).await),
        &Value::Unit
    );
    drop(server);
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    assert_eq!(result(&invoke(&mut owner, forget).await), &Value::Unit);
    let request = SourceMessage::FetchSource {
        request_id: 11,
        space: target.0.to_vec(),
        plan_hash,
    }
    .encode()
    .unwrap();
    assert!(matches!(
        SourceMessage::decode(&exchange(&mut owner, request).await),
        Some(SourceMessage::SourceReply {
            result: commonfabric_core_abi::source::SourceResult::Refused,
            ..
        })
    ));
}

#[tokio::test]
async fn binary_outcome_lookup_reclaims_expired_retries_and_preserves_recent_ones() {
    use commonfabric_core_store::{binding::Store, events::EventTarget};
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    drop(server);
    // Seed both sides of the production retention horizon without sleeping
    // for the full retry window or replacing the binary's clock.
    let database = sharded_path(&dir.path().join("spaces/data"), target.0).join("space.sqlite");
    let actor = PrincipalId(id(1));
    let verb = SpaceVerbId::Unname;
    let site = EventTarget {
        instance: target.1,
        handler: verb as u32,
        owning_row: None,
    };
    let mut core = core::SpaceInstance::open(Store::open(&database).unwrap(), true).unwrap();
    let ancient = now() as i64 - 2 * 86_400_000;
    for (n, time) in [(1, ancient), (2, now() as i64)] {
        core.set_call(Some(core::Call {
            instance: target.1,
            key: vec![n; 32],
            digest: [7; 32],
            created: time,
            provenance: None,
        }));
        core.refuse(actor, verb, ReasonClass::Guard, time).unwrap();
        assert!(
            core.store()
                .space_receipt(actor, site, &[n; 32])
                .unwrap()
                .is_some()
        );
    }
    core.into_store().unwrap().park().unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let query = |n| {
        OutcomeQuery {
            request_id: 9,
            space_id: target.0,
            target: content_hash(&site.encode()),
            client_event_id: [n; 32],
        }
        .encode()
        .unwrap()
    };
    // The first question makes the server trim, which happens after the answer. Until
    // then the server still finds the old outcome.
    let limit = std::time::Instant::now() + std::time::Duration::from_secs(60);
    let old = loop {
        let old = Settled::decode(&exchange(&mut owner, query(1)).await).unwrap();
        if !matches!(old.state, SettledState::Found(_)) {
            break old;
        }
        assert!(std::time::Instant::now() < limit, "The server did not trim");
    };
    assert!(
        matches!(old.state,SettledState::NotRecorded{trimmed_before_ms} if trimmed_before_ms>ancient),
        "{old:?}"
    );
    let current = Settled::decode(&exchange(&mut owner, query(2)).await).unwrap();
    assert!(matches!(current.state, SettledState::Found(_)));
}

#[path = "support/harness.rs"]
mod harness;

#[tokio::test]
async fn t_xspace_15_revoked_unknown_and_deleted_spaces_refuse_in_equal_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let mut reader = server.connect(2).await;
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    subscribe(&mut reader, target, 2).await;
    commit(&mut owner, target, 2, SpaceVerb::Revoke(person(2))).await;
    let _ended = receive(&mut reader).await;
    // Compare the same session sequence number for each first request.
    let mut reader = server.connect(2).await;
    let revoked = exchange(&mut reader, subscription(target.0, target.1, 2)).await;
    assert!(matches!(
        ServerMessage::decode(&revoked),
        Ok(ServerMessage::Refusal(_))
    ));
    assert_eq!(
        revoked,
        exchange(
            &mut server.connect(2).await,
            subscription(id(11), target.1, 2)
        )
        .await
    );
    commit(&mut owner, target, 3, SpaceVerb::Delete(target.0)).await;
    assert_eq!(
        revoked,
        exchange(
            &mut server.connect(2).await,
            subscription(target.0, target.1, 2)
        )
        .await
    );
    server.stop().await;
}

#[tokio::test]
async fn t_space_13_members_visible_to_readers_only_without_history() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let mut reader = server.connect(2).await;
    let mut outsider = server.connect(3).await;
    let denied = exchange(&mut outsider, subscription(target.0, target.1, 3)).await;
    assert!(matches!(
        ServerMessage::decode(&denied).unwrap(),
        ServerMessage::Refusal(_)
    ));
    assert_eq!(
        denied,
        exchange(
            &mut server.connect(3).await,
            subscription(id(11), target.1, 3)
        )
        .await
    );
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    commit(
        &mut owner,
        target,
        2,
        SpaceVerb::Grant(person(3), Role::Sender),
    )
    .await;
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(Subject::Everyone, Role::Sender),
    )
    .await;
    assert!(matches!(
        read(&mut outsider, target, 3, vec![], None).await,
        ServerMessage::Refusal(_)
    ));
    for view in [4, 6, 7] {
        assert!(matches!(
            read(&mut reader, target, view, vec![], None).await,
            ServerMessage::Refusal(_)
        ));
    }
    let first = subscribe(&mut reader, target, 3).await;
    assert_eq!(ids(&first.rows).len(), 4);
    for subject in [id(1).to_vec(), id(2).to_vec(), id(3).to_vec(), vec![]] {
        assert_value(&first.rows, Value::Bytes(subject));
    }
    for role in [Role::Owner, Role::Reader, Role::Sender] {
        assert_value(&first.rows, Value::Enum(role as u32));
    }
    commit(
        &mut owner,
        target,
        4,
        SpaceVerb::Grant(person(3), Role::Writer),
    )
    .await;
    let next = rows(&mut owner, target, 3, None).await;
    assert_eq!(ids(&first.rows), ids(&next));
    commit(&mut owner, target, 5, SpaceVerb::Revoke(person(3))).await;
    commit(
        &mut owner,
        target,
        6,
        SpaceVerb::Grant(person(3), Role::Writer),
    )
    .await;
    assert_ne!(ids(&next), ids(&rows(&mut owner, target, 3, None).await));
    server.stop().await;
}

#[tokio::test]
async fn t_space_13_room_members_advance_and_end_in_the_revoking_frame() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"import {members,pattern,type PatternState,type Default} from '@commonfabric/pattern-language';
    export const Page=pattern((s:PatternState<{name:Default<string,"">}>)=>({
        people:members().map(m=>m.role),count:members().length
    }));"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!()
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let view = lock.views.active["entry#Page.people"];
    let mut owner = server.connect(1).await;
    let mut writer = server.connect(2).await;
    let mut newcomer = server.connect(3).await;
    let first = subscribe(&mut writer, app, view).await;
    assert_eq!(ids(&first.rows).len(), 2);
    assert_value(&first.rows, Value::Enum(0));
    assert_value(&first.rows, Value::Enum(3));
    commit(
        &mut owner,
        target,
        5,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let (added, ended) = FrameMessage::decode_batch(&receive(&mut writer).await).unwrap();
    assert!(ended.is_empty());
    assert_value(&added.deltas[0].delta, Value::Enum(1));
    let mut keys =
        commonfabric_core_abi::resolve::released_rows(&added.deltas[0].delta, true).unwrap();
    keys.sort();
    keys.dedup();
    assert_eq!(keys.len(), 1);
    assert!(!ids(&first.rows).contains(&keys[0]));
    let snapshot = subscribe(&mut newcomer, app, view).await;
    assert_eq!(ids(&snapshot.rows).len(), 3);
    assert!(ids(&snapshot.rows).contains(&keys[0]));
    commit(&mut owner, target, 6, SpaceVerb::Revoke(person(3))).await;
    let (removed, ended) = FrameMessage::decode_batch(&receive(&mut writer).await).unwrap();
    assert!(ended.is_empty());
    assert!(removed.deltas[0].delta.windows(32).any(|w| w == keys[0]));
    let (batch, ended) = FrameMessage::decode_batch(&receive(&mut newcomer).await).unwrap();
    assert!(batch.deltas.is_empty());
    assert_eq!(ended.len(), 1);
    assert_eq!(ended[0].sub_id, view);
    server.stop().await;
}

#[tokio::test]
async fn membership_receipt_and_roster_precede_the_insertion_handler_delta() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"import {members,onInsert,handler,pattern,UI,type Principal,type PatternState,type Default} from '@commonfabric/pattern-language';
    type State={notice:Default<string,"waiting">};
    type Entry={group?:string;role:"sender"|"reader"|"writer"|"owner";subject?:Principal};
    const record=handler<Entry,State>((entry,s)=>{s.notice=entry.group ?? "recorded";});
    export const Page=pattern((s:PatternState<State>)=>{
        onInsert(members(),record(s));
        return {[UI]:<div>{members().length} {s.notice}</div>};
    });"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!()
    };
    let socket = socket::authenticate_url(format!("ws://{}/ws", server.addr), 1).await;
    let (mut owner, first) = socket::subscription(
        socket,
        target.0.to_vec(),
        instance.clone(),
        false,
        lock.views.active["entry#Page.[UI]"],
    )
    .await;
    let grant = commit(
        &mut owner,
        target,
        5,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let [roster] = grant.deltas.as_slice() else {
        panic!("{grant:?}")
    };
    assert_eq!(roster.sub_id, first.sub_id);
    let (follow, ended) = FrameMessage::decode_batch(&receive(&mut owner).await).unwrap();
    assert!(ended.is_empty() && follow.replies.is_empty());
    let [notice] = follow.deltas.as_slice() else {
        panic!("{follow:?}")
    };
    assert_eq!(notice.sub_id, first.sub_id);
    assert!(!notice.delta.is_empty());
    server.stop().await;
}

#[tokio::test]
async fn t_space_13_member_rule_runs_without_a_subscription() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let source = r#"import {members,onInsert,handler,pattern,type Principal,type PatternState,type Default} from '@commonfabric/pattern-language';
    type State={history:Default<{count:number}[],[]>};
    type Entry={role:"sender"|"reader"|"writer"|"owner";subject?:Principal};
    const record=handler<Entry,State>((entry,s)=>{s.history.push({count:members().length});});
    export const Page=pattern((s:PatternState<State>)=>{
        onInsert(members(),record(s));
        return {counts:s.history.map(row=>row.count)};
    });"#;
    let (frame, lock, target) =
        instantiate_bound_root(&server, "main.tsx", &[("main.tsx", source)], |_| {
            Default::default()
        })
        .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!()
    };
    let app = (target.0, instance.as_slice().try_into().unwrap());
    let mut owner = server.connect(1).await;
    commit(
        &mut owner,
        target,
        5,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    commit(
        &mut owner,
        target,
        6,
        SpaceVerb::Grant(person(3), Role::Writer),
    )
    .await;
    commit(
        &mut owner,
        target,
        7,
        SpaceVerb::Grant(person(4), Role::Reader),
    )
    .await;
    drop(owner);
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut reader = server.connect(4).await;
    let rows = rows(
        &mut reader,
        app,
        lock.views.active["entry#Page.counts"],
        None,
    )
    .await;
    assert_eq!(ids(&rows).len(), 2);
    for count in [3.0f64, 4.0] {
        assert_value(&rows, Value::Number(count.to_bits()));
    }
    server.stop().await;
}

#[tokio::test]
async fn instance_arguments_check_each_provider_as_the_current_reader() {
    use commonfabric_core_client::{Client, Credentials, Journal, Read, parse_lenient};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let note = include_str!("../../../../patterns/system/loom/note.tsx");
    let loom = include_str!("../../../../patterns/system/loom/main.tsx");
    let (frame, _, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", loom), ("note.tsx", note)],
        |_| Default::default(),
        false,
    )
    .await;
    let address = |space, frame: &FrameMessage| {
        let Value::Bytes(instance) = result(frame) else {
            panic!("{frame:?}")
        };
        format!(
            "cf://{}/{}/cfrow1:{}",
            server.addr,
            did(&space),
            hex::encode(instance)
        )
    };
    let app = address(target.0, &frame);
    let mut owner = server.connect(1).await;
    let (saved, _) = save(
        &mut owner,
        target,
        note,
        None,
        options(11, Condition::First),
    )
    .await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let mut event = instantiate(target, &lock, Default::default());
    event.client_event_id = vec![12; 32];
    let local = address(target.0, &invoke(&mut owner, event).await);

    let (remote, _, other) = install_instance(
        &server,
        11,
        "profile.tsx",
        &[(
            "profile.tsx",
            include_str!("../../cf/tests/fixtures/instance-refs/profile.tsx"),
        )],
        |_| Default::default(),
        true,
    )
    .await;
    commit(&mut owner, other, 49, SpaceVerb::Revoke(person(2))).await;
    let profile = address(other.0, &remote);
    let endpoint = format!("ws://{}", server.addr);
    let connect = |n| {
        Client::connect(
            &endpoint,
            Arc::new(Credentials {
                signer: key(n),
                chain: vec![],
                scope: None,
                deployment: Some(key(99).did().clone()),
            }),
            Journal(dir.path().join(format!("journal-{n}"))),
            None,
        )
    };
    let mut ada = connect(1).await.unwrap();
    let mut ben = connect(2).await.unwrap();
    let verb = |app: &str, name: &str| parse_lenient(&format!("{app}/{name}"), None).unwrap();
    let add = verb(&app, "addPanel");
    let panel = |piece: &str| json!({"piece":piece,"label":"Notebook"});
    let mut confirm = |_: &serde_json::Value| Ok(false);
    let reply = ada
        .call(&add, panel(&local), [21; 32], &mut confirm)
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    // Loom panels accept any readable instance regardless of its exports.
    let reply = ada
        .call(&add, panel(&profile), [22; 32], &mut confirm)
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let join = verb(&app, "join");
    let reply = ada
        .call(
            &join,
            json!({"displayName":"Copy","profile":&local}),
            [26; 32],
            &mut confirm,
        )
        .await
        .unwrap();
    assert_eq!(reply["class"], "handler", "{reply}");
    let reply = ada
        .call(
            &verb(&profile, "publish"),
            json!({"name":"Ada Lovelace"}),
            [23; 32],
            &mut confirm,
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let args = json!({"displayName":"Copy","profile":profile});
    // SPACE-10: checking the private profile controls the public append.
    let denied = ada
        .call(&join, args.clone(), [27; 32], &mut confirm)
        .await
        .unwrap();
    assert_eq!(denied["class"], "label", "{denied}");
    commit(
        &mut owner,
        other,
        47,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    let reply = ada
        .call(&join, args.clone(), [24; 32], &mut confirm)
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    let roster = verb(&app, "roster");
    let read = ada.read(&roster, Read::default()).await.unwrap();
    assert!(read["edits"].to_string().contains("Ada Lovelace"), "{read}");
    let read = ben.read(&roster, Read::default()).await.unwrap();
    assert!(read["edits"].to_string().contains("Ada Lovelace"), "{read}");
    commit(&mut owner, other, 48, SpaceVerb::Revoke(Subject::Everyone)).await;
    let read = ben.read(&roster, Read::default()).await.unwrap();
    assert!(read["edits"].to_string().contains("Copy"), "{read}");
    let mut replay = connect(1).await.unwrap();
    let receipt = replay.replay([24; 32]).await.unwrap();
    assert_eq!(receipt["status"], "committed", "{receipt}");
    drop(replay);

    let observer = connect(2).await.unwrap();
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let updates = observer.follow(&roster, Read::default(), |v| {
        tx.send(v)?;
        Ok(())
    });
    let changes = async {
        assert!(
            rx.recv().await.unwrap()["edits"]
                .to_string()
                .contains("Copy")
        );
        commit(
            &mut owner,
            other,
            50,
            SpaceVerb::Grant(person(2), Role::Reader),
        )
        .await;
        assert!(
            rx.recv().await.unwrap()["edits"]
                .to_string()
                .contains("Ada Lovelace")
        );
        // Remember both IDs on the same socket. Submit the well-formed
        // join after revocation without going through the client's lookup.
        let mut stale = server.connect(2).await;
        for address in [&app, &profile] {
            assert!(matches!(
                lookup_address(&mut stale, address.clone()).await,
                Resolved::Found { .. }
            ));
        }
        commit(&mut owner, other, 51, SpaceVerb::Revoke(person(2))).await;
        let path = dir
            .path()
            .join("journal-1")
            .join(format!("{}.entry", hex::encode([24; 32])));
        let entry = fs::read(path).unwrap();
        let mut payload =
            commonfabric_core_protocol::wire::Reader::payload(entry.strip_prefix(b"CFJR").unwrap());
        let bytes = commonfabric_core_protocol::payload::blob(&mut payload).unwrap();
        let ClientMessage::Event(mut message) = ClientMessage::decode(bytes).unwrap() else {
            panic!()
        };
        message.client_event_id = vec![52; 32];
        let refused = invoke(&mut stale, message).await;
        assert!(
            matches!(&refused.outcomes[0].kind,Outcome::Refused{reason} if reason.class()==ReasonClass::NotFound),
            "{refused:?}"
        );
        assert!(
            rx.recv().await.unwrap()["edits"]
                .to_string()
                .contains("Copy")
        );
    };
    tokio::select! {
        result=updates => panic!("subscription ended: {result:?}"),
        result=tokio::time::timeout(std::time::Duration::from_secs(10),changes) => result.unwrap(),
    }
    for piece in [
        profile,
        format!("cfrow1:{}", "ab".repeat(32)),
        format!("cf://{}/{}", server.addr, did(&id(70))),
    ] {
        let err = ben
            .call(&add, panel(&piece), [25; 32], &mut confirm)
            .await
            .unwrap_err();
        assert_eq!(
            err.downcast_ref::<commonfabric_core_client::Failure>()
                .unwrap()
                .0["status"],
            "not-found"
        );
    }
    let err = ada
        .call(&add, panel("cfrow1:abc"), [26; 32], &mut confirm)
        .await
        .unwrap_err();
    assert_eq!(
        err.downcast_ref::<commonfabric_core_client::Failure>()
            .unwrap()
            .0["status"],
        "usage"
    );
    drop((ada, ben, owner));
    server.stop().await;
}

const BOOK: &str = r#"
import {pattern, handler, type PatternState, type InstanceRef, type Default,
    type AdmitsSender, type PerUser, type Confidential, type CurrentPrincipal}
    from "@commonfabric/pattern-language";
type Card = {title:string};
type Entry = {piece:InstanceRef<Card>};
type Private = PerUser<Confidential<Default<Entry[], []>, readonly [{
    type:"https://commonfabric.org/cfc/atom/User"; subject:CurrentPrincipal
}]>>;
type State = {shared:Default<Entry[], []>; personal:Private; names:Default<{name:string}[],[]>};
const append = handler<AdmitsSender<{piece:InstanceRef<Card>}>, Pick<State,"shared">>(
    ({piece},s)=>{s.shared.push({piece});});
const keep = handler<{piece:InstanceRef<Card>}, Pick<State,"personal">>(
    ({piece},s)=>{s.personal.push({piece});});
const copy = handler<{piece:InstanceRef<Card>}, Pick<State,"names">>(
    ({piece},s)=>{s.names.push({name:piece.title});});
export const Book = pattern((s:PatternState<State>)=>({
    append:append(s), keep:keep(s), copy:copy(s),
    titles:s.shared.map(row=>row.piece.title),
    count:s.shared.length, saved:s.personal.length, copied:s.names.length
}));
"#;

struct Book {
    target: Space,
    source: Space,
    app: Space,
    note: Space,
    base: String,
    piece: String,
    description: Described,
}

impl Book {
    async fn install(server: &Server, owner: &mut Socket) -> Self {
        let (book, _, target) = install_instance(
            server,
            10,
            "main.tsx",
            &[("main.tsx", BOOK)],
            |_| Default::default(),
            false,
        )
        .await;
        let (note, _, source) = install_instance(
            server,
            11,
            "note.tsx",
            &[(
                "note.tsx",
                include_str!("../../../../patterns/system/loom/note.tsx"),
            )],
            |_| Default::default(),
            false,
        )
        .await;
        let instance = |space, f: &FrameMessage| -> Space {
            let Value::Bytes(bytes) = result(f) else {
                panic!("{f:?}")
            };
            (space, bytes.as_slice().try_into().unwrap())
        };
        let address = |(space, id): Space| {
            format!(
                "cf://{}/{}/cfrow1:{}",
                server.addr,
                did(&space),
                hex::encode(id)
            )
        };
        let app = instance(target.0, &book);
        let note = instance(source.0, &note);
        let describe = Describe {
            request_id: 1,
            space: app.0,
            instance: app.1,
        }
        .encode()
        .unwrap();
        let description = Described::decode(&exchange(owner, describe).await).unwrap();
        Self {
            target,
            source,
            app,
            note,
            base: address(app),
            piece: address(note),
            description,
        }
    }

    fn export(&self, name: &str) -> &commonfabric_core_abi::describe::Export {
        self.description
            .exports
            .iter()
            .find(|v| v.name == name)
            .unwrap()
    }

    fn call(
        &self,
        name: &str,
        n: u8,
        piece: commonfabric_core_protocol::argument::Argument,
    ) -> EventMessage {
        use commonfabric_core_protocol::{argument::encode_arguments, describe::Type};
        let verb = self.export(name);
        let Some(Type::Record(fields)) = &verb.event else {
            panic!()
        };
        let bytes = encode_arguments(&[(fields[0].id, piece)].into()).unwrap();
        let mut m = event(self.app, n, SpaceVerbId::Leave, bytes, None);
        m.handler = verb.id;
        m.plan = Some(self.description.plan_hash.0);
        m
    }

    fn external(&self) -> commonfabric_core_protocol::argument::Argument {
        commonfabric_core_protocol::argument::Argument::ExternalInstance {
            space: self.note.0,
            instance: self.note.1,
        }
    }
}

#[tokio::test]
async fn instance_exports_protect_private_reads_and_public_writes() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let book = Book::install(&server, &mut owner).await;
    commit(&mut owner, book.source, 4, SpaceVerb::Revoke(person(2))).await;
    assert!(matches!(
        lookup_address(&mut owner, book.piece.clone()).await,
        Resolved::Found { .. }
    ));
    let denied = invoke(&mut owner, book.call("copy", 5, book.external())).await;
    assert!(
        matches!(&denied.outcomes[0].kind, Outcome::Refused{reason} if reason.class()==ReasonClass::Label),
        "{denied:?}"
    );
    assert_value(
        &rows(&mut owner, book.app, book.export("copied").id, None).await,
        Value::Number(0f64.to_bits()),
    );
    assert_eq!(
        result(&invoke(&mut owner, book.call("append", 6, book.external())).await),
        &Value::Unit
    );
    let titles = book.export("titles").id;
    assert_value(
        &rows(&mut owner, book.app, titles, None).await,
        Value::text(&"Note".into()),
    );
    let scope = Scope {
        reads: Some(vec![]),
        ..Scope::ALL
    };
    let (mut limited, control) = server
        .scoped(1, vec![], Some(scope.encode().unwrap()))
        .await;
    assert!(matches!(control, Control::Welcome { .. }));
    assert_hidden(&mut limited, book.app, titles).await;
    commit(
        &mut owner,
        book.source,
        7,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    // The view is data of its own space too, which has no `everyone` entry.
    assert_hidden(&mut limited, book.app, titles).await;
    commit(
        &mut owner,
        book.target,
        9,
        SpaceVerb::Grant(Subject::Everyone, Role::Reader),
    )
    .await;
    assert_value(
        &rows(&mut limited, book.app, titles, None).await,
        Value::text(&"Note".into()),
    );
    assert_eq!(
        result(&invoke(&mut owner, book.call("copy", 8, book.external())).await),
        &Value::Unit
    );
    // A session that may only send has the same answer for each verb that it may
    // not send, also if there is no such verb (DATA-61).
    let scope = Scope {
        role: Ceiling::Sender,
        ..Scope::ALL
    };
    let (mut sender, control) = server
        .scoped(1, vec![], Some(scope.encode().unwrap()))
        .await;
    assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
    let exported = book.call("copy", 9, book.external());
    let mut missing = book.call("copy", 10, book.external());
    missing.handler ^= 1 << 20;
    for event in [exported, missing] {
        let denied = invoke(&mut sender, event).await;
        assert!(
            matches!(&denied.replies[0].kind, Outcome::Rejected{reason} if reason.class()==ReasonClass::NotFound),
            "{denied:?}"
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn instance_arguments_require_session_delivery_and_respect_the_acts_for_floor() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_protocol::argument::Argument;
    use commonfabric_core_store::instances::ExternalInstance;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let book = Book::install(&server, &mut owner).await;
    let digest = ExternalInstance {
        space: book.note.0,
        instance: Id::from_bytes(book.note.1),
    }
    .handle();
    let mut fresh = server.connect(1).await;
    assert!(matches!(
        lookup_address(&mut fresh, book.base.clone()).await,
        Resolved::Found { .. }
    ));
    for (n, argument) in [
        (5, book.external()),
        (
            6,
            Argument::ExternalInstance {
                space: book.app.0,
                instance: book.app.1,
            },
        ),
        (7, Argument::Handle(*digest.as_bytes())),
    ] {
        let denied = invoke(&mut fresh, book.call("append", n, argument)).await;
        assert!(
            matches!(&denied.outcomes[0].kind, Outcome::Refused{reason} if reason.class()==ReasonClass::NotFound),
            "{denied:?}"
        );
    }
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(1),
        key(3).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let scope = Scope {
        reads: Some(vec![key(1).did().clone()]),
        ..Scope::ALL
    };
    let (mut agent, control) = server
        .scoped(
            3,
            vec![link.encode().unwrap()],
            Some(scope.encode().unwrap()),
        )
        .await;
    assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
    assert!(matches!(
        lookup_address(&mut agent, book.piece.clone()).await,
        Resolved::Found { .. }
    ));
    let denied = invoke(&mut agent, book.call("append", 8, book.external())).await;
    assert!(
        matches!(&denied.outcomes[0].kind, Outcome::Refused{reason} if reason.class()==ReasonClass::Label),
        "{denied:?}"
    );
    let kept = invoke(&mut agent, book.call("keep", 9, book.external())).await;
    assert!(
        matches!(kept.outcomes[0].kind, Outcome::Committed { .. }),
        "{kept:?}"
    );
    for (view, expected) in [("count", 0f64), ("saved", 1f64)] {
        assert_value(
            &rows(&mut owner, book.app, book.export(view).id, None).await,
            Value::Number(expected.to_bits()),
        );
    }
    server.stop().await;
}

#[tokio::test]
async fn instance_sender_replays_after_reconnect_and_provider_revocation() {
    use commonfabric_core_client::{Client, Credentials, Journal, parse_lenient};
    use serde_json::json;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let book = Book::install(&server, &mut owner).await;
    commit(&mut owner, book.target, 4, SpaceVerb::Revoke(person(2))).await;
    commit(
        &mut owner,
        book.target,
        5,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    let endpoint = format!("ws://{}", server.addr);
    let connect = || {
        Client::connect(
            &endpoint,
            Arc::new(Credentials {
                signer: key(2),
                chain: vec![],
                scope: None,
                deployment: Some(key(99).did().clone()),
            }),
            Journal(dir.path().join("sender")),
            None,
        )
    };
    let mut sender = connect().await.unwrap();
    let address = parse_lenient(&format!("{}/append", book.base), None).unwrap();
    let receipt = sender
        .call(&address, json!({"piece":book.piece}), [8; 32], &mut |_| {
            Ok(false)
        })
        .await
        .unwrap();
    assert_eq!(receipt["status"], "committed", "{receipt}");
    drop(sender);
    assert_eq!(
        connect().await.unwrap().replay([8; 32]).await.unwrap(),
        receipt
    );
    commit(&mut owner, book.source, 9, SpaceVerb::Revoke(person(2))).await;
    assert_eq!(
        connect().await.unwrap().replay([8; 32]).await.unwrap(),
        receipt
    );
    assert_value(
        &rows(&mut owner, book.app, book.export("count").id, None).await,
        Value::Number(1f64.to_bits()),
    );
    server.stop().await;
}

#[tokio::test]
async fn a_receipt_alone_allows_the_next_event_to_reference_its_row() {
    use commonfabric_core_exec::{Datum, Reference, RowKey, Value as V};
    use commonfabric_core_ir::{identity::Id, plan::RelationId};
    let dir = tempfile::tempdir().unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let source = r#"
import {pattern,handler,type PatternState,type Default,type Principal} from '@commonfabric/pattern-language';
interface Item {title:string}
type State = {owner:Principal; items:Default<Item[],[]>};
const record=handler<{},State>((_,s,{issuer})=>{
  if (issuer !== s.owner) throw new Error("Owner required");
  s.items.push({title:"recorded"});
});
const mark=handler<{item:Item},State>(({item},s)=>{
  const row=s.items.find(r=>r===item);
  if(row!==undefined) row.title="marked";
});
export const Inbox=pattern((s:PatternState<State>,{viewer})=>{
  const items=s.items.filter((_)=>viewer===s.owner);
  return {items:items.map(row=>row.title),record:record(s),mark:mark(s)};
});
"#;
    let (saved, _) = save(
        &mut owner,
        target,
        source,
        None,
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted { lock, .. } = saved else {
        panic!("{saved:?}")
    };
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let app = Inbox::bind(&mut owner, target, &lock).await;
    let first = invoke(&mut owner, app.call(9, "record")).await;
    assert!(first.deltas.is_empty());
    let Outcome::Receipt(receipt) = &first.replies[0].kind else {
        panic!("{first:?}")
    };
    let Disposition::Committed { minted, .. } = &receipt.disposition else {
        panic!("{receipt:?}")
    };
    let row = RowKey {
        relation: RelationId(lock.relations.active["entry#Inbox.items"]),
        id: Id::from_bytes(minted[0].id),
    };
    let mut mark = app.call(10, "mark");
    let mut input = socket::browser_event(&owner, 10, app.description.plan_hash, &[10; 32]);
    input.arguments = [(
        0,
        Datum::new(
            V::Reference(Reference::Row(row)),
            commonfabric_core_kernel::LabelDictionary::new().public(),
        ),
    )]
    .into();
    let ClientMessage::Event(encoded) =
        ClientMessage::decode(&commonfabric_core_abi::Core::encode_event(&input).unwrap()).unwrap()
    else {
        panic!()
    };
    mark.arguments = encoded.arguments;
    let second = invoke(&mut owner, mark).await;
    assert!(
        matches!(second.outcomes[0].kind, Outcome::Committed { .. }),
        "{second:?}"
    );
    app.assert_items(&mut owner, None, &["marked"]).await;
}

#[tokio::test]
async fn concurrent_socket_writers_share_syncs_and_receive_their_own_counter_outcomes() {
    concurrent_counter(false).await;
}

#[tokio::test]
async fn group_callers_receive_their_own_outcomes_when_a_middle_socket_disconnects() {
    concurrent_counter(true).await;
}

async fn concurrent_counter(disconnect: bool) {
    const COUNTER: &str = r#"
import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {value:Default<number,0>};
const increment=handler<void,State>((_,s)=>{s.value=s.value+1;return s.value;});
export const Counter=pattern((s:PatternState<State>)=>({increment:increment(s),value:s.value}));
"#;
    const N: u8 = 12;
    let dir = tempfile::tempdir().unwrap();
    fs::write(dir.path().join("work.jsonl"), "").unwrap();
    let server = Binary::launch(dir.path(), serde_json::json!({}));
    let mut owner = server.socket(1).await;
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let (saved, _) = save(
        &mut owner,
        target,
        COUNTER,
        None,
        options(1, Condition::First),
    )
    .await;
    let SaveResult::Accepted {
        lock, plan_hash, ..
    } = saved
    else {
        panic!("{saved:?}")
    };
    let lock =
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
    let created = invoke(&mut owner, instantiate(target, &lock, Default::default())).await;
    let Value::Bytes(instance) = result(&created) else {
        panic!()
    };
    let app: Space = (target.0, instance.as_slice().try_into().unwrap());
    let describe = Describe {
        space: app.0,
        instance: app.1,
        request_id: 1,
    }
    .encode()
    .unwrap();
    let mut senders = Vec::new();
    for n in 0..=N {
        let mut socket = server.socket(1).await;
        let desc = Described::decode(&exchange(&mut socket, describe.clone()).await).unwrap();
        let mut m = event(app, 10 + n, SpaceVerbId::Leave, vec![0; 4], None);
        m.handler = desc
            .exports
            .iter()
            .find(|e| e.name == "increment")
            .unwrap()
            .id;
        m.plan = Some(plan_hash);
        senders.push((socket, m));
    }
    let (mut warm, m) = senders.pop().unwrap();
    // The server writes the line of an event into its work log when the event's
    // turn ends, which can be after the answer. The space handles its events one
    // turn after the other, so the answer to a repeat follows that line.
    for _ in 0..2 {
        assert_eq!(
            result(&invoke(&mut warm, m.clone()).await),
            &Value::Number(1f64.to_bits())
        );
    }
    let path = dir.path().join("work.jsonl");
    fs::write(&path, "").unwrap();
    let retry = senders[0].1.clone();
    let middle = usize::from(N / 2);
    let interrupted = senders[middle].1.clone();
    let replies = futures_util::future::join_all(senders.into_iter().enumerate().map(
        |(index, (mut socket, m))| async move {
            if disconnect && index == middle {
                let request = ClientMessage::Event(m).encode().unwrap();
                socket.send(Message::Binary(request.into())).await.unwrap();
                drop(socket);
                return None;
            }
            let reply = invoke(&mut socket, m.clone()).await;
            assert_eq!(reply.replies.len(), 1);
            assert_eq!(reply.replies[0].client_event_id, m.client_event_id);
            let Value::Number(bits) = result(&reply) else {
                panic!("{reply:?}")
            };
            Some(f64::from_bits(*bits) as u8)
        },
    ))
    .await;
    let mut values = replies.into_iter().flatten().collect::<Vec<_>>();
    assert_eq!(values.len(), usize::from(N) - usize::from(disconnect));
    if disconnect {
        // Replay covers both disconnects before admission and lost replies.
        // In either case every increment must appear exactly once.
        let reply = invoke(&mut warm, interrupted).await;
        let Value::Number(bits) = result(&reply) else {
            panic!("{reply:?}")
        };
        values.push(f64::from_bits(*bits) as u8);
    }
    let expected = values[0];
    values.sort();
    assert_eq!(values, (2..=N + 1).collect::<Vec<_>>());
    assert_eq!(
        result(&invoke(&mut warm, retry).await),
        &Value::Number(f64::from(expected).to_bits())
    );
    // The answer to the repeat follows the lines of all the calls before it.
    let work = fs::read_to_string(path).unwrap();
    let syncs = work
        .lines()
        .map(|l| {
            serde_json::from_str::<serde_json::Value>(l).unwrap()["writer"]["syncs"]
                .as_u64()
                .unwrap()
        })
        .sum::<u64>();
    eprintln!("{N} concurrent calls used {syncs} writer syncs");
    assert!(syncs > 0 && syncs < u64::from(N), "{work}");
}

#[path = "support/configured_references.rs"]
mod configured_references;
#[path = "support/created_upgrades.rs"]
mod created_upgrades;
#[path = "support/cross_space_verbs.rs"]
mod cross_space_verbs;

#[path = "support/absent_instances.rs"]
mod absent_instances;
#[path = "support/absent_lists.rs"]
mod absent_lists;
#[path = "support/branched_instances.rs"]
mod branched_instances;
#[path = "support/edited_roles.rs"]
mod edited_roles;
#[path = "support/editor_page_instances.rs"]
mod editor_page_instances;
#[path = "support/event_calls.rs"]
mod event_calls;
#[path = "support/failed_calls.rs"]
mod failed_calls;
#[path = "support/failed_parts.rs"]
mod failed_parts;
#[path = "support/given_records.rs"]
mod given_records;
#[path = "support/instance_bindings.rs"]
mod instance_bindings;
#[path = "support/interface_changes.rs"]
mod interface_changes;
#[path = "support/left_out_inputs.rs"]
mod left_out_inputs;
#[path = "support/linked_notes.rs"]
mod linked_notes;
#[path = "support/list_orders.rs"]
mod list_orders;
#[path = "support/list_positions.rs"]
mod list_positions;

#[path = "support/lent_lists.rs"]
mod lent_lists;

#[path = "support/instances_beside_parts.rs"]
mod instances_beside_parts;
#[path = "support/named_readers.rs"]
mod named_readers;
#[path = "support/older_fields.rs"]
mod older_fields;
#[path = "support/older_indexes.rs"]
mod older_indexes;
#[path = "support/open_again.rs"]
mod open_again;
#[path = "support/optional_fields.rs"]
mod optional_fields;
#[path = "support/page_limits.rs"]
mod page_limits;
#[path = "support/pages_of_others.rs"]
mod pages_of_others;
#[path = "support/part_defaults.rs"]
mod part_defaults;
#[path = "support/part_lookups.rs"]
mod part_lookups;
#[path = "support/part_requirements.rs"]
mod part_requirements;
#[path = "support/plan_loads.rs"]
mod plan_loads;
#[path = "support/prediction_rows.rs"]
mod prediction_rows;
#[path = "support/private_instances.rs"]
mod private_instances;
#[path = "support/recompiled_plans.rs"]
mod recompiled_plans;
#[path = "support/refused_plans.rs"]
mod refused_plans;
#[path = "support/removed_instances.rs"]
mod removed_instances;
#[path = "support/removed_patterns.rs"]
mod removed_patterns;
#[path = "support/roles.rs"]
mod roles;
#[path = "support/root_upgrades.rs"]
mod root_upgrades;
#[path = "support/saved_types.rs"]
mod saved_types;
#[path = "support/shared_text_edits.rs"]
mod shared_text_edits;
#[path = "support/stored_readers.rs"]
mod stored_readers;
#[path = "support/stricter_labels.rs"]
mod stricter_labels;
#[path = "support/typed_fields.rs"]
mod typed_fields;
#[path = "support/typed_texts.rs"]
mod typed_texts;
#[path = "support/undone_rows.rs"]
mod undone_rows;
#[path = "support/wished_instances.rs"]
mod wished_instances;
#[path = "support/wished_lists.rs"]
mod wished_lists;
#[path = "support/work_of_a_press.rs"]
mod work_of_a_press;

#[tokio::test]
async fn retained_verb_dispatches_after_the_provider_adds_an_optional_argument() {
    use commonfabric_core_compiler::PlanLock;
    let provider = r#"
import {pattern,handler,UI,type PatternState,type Default} from '@commonfabric/pattern-language';
type State = {title:Default<string,"initial">};
const set = handler<{},State>((_,s)=>{s.title="first";});
export const Note = pattern((s:PatternState<State>)=>({set:set(s),title:s.title,[UI]:<span>Note</span>}));
"#;
    let caller = r#"
import {pattern,handler,type PatternState,type InstanceRef,type Verb} from '@commonfabric/pattern-language';
interface Note { set:Verb<{}> }
type State = {note:InstanceRef<Note>};
const send = handler<{},State>((_,s)=>{s.note.set({});});
export const Caller = pattern((s:PatternState<State>)=>({send:send(s)}));
"#;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (frame, lock, target) = install_instance(
        &server,
        10,
        "main.tsx",
        &[("main.tsx", provider)],
        |_| Default::default(),
        false,
    )
    .await;
    let Value::Bytes(instance) = result(&frame) else {
        panic!("{frame:?}")
    };
    let note = (target.0, instance.as_slice().try_into().unwrap());
    let title = lock.views.active["entry#Note.title"];
    let mut owner = server.connect(1).await;
    let (saved, _) = save(
        &mut owner,
        target,
        caller,
        None,
        options(4, Condition::First),
    )
    .await;
    let SaveResult::Accepted {
        lock: caller_lock, ..
    } = saved
    else {
        panic!("{saved:?}")
    };
    let caller_lock = PlanLock::parse(std::str::from_utf8(&caller_lock).unwrap()).unwrap();
    let input = caller_lock.exports.active["input:entry#Caller.note"];
    let args = arguments(
        &[
            (1, Value::Bytes(hex::decode(caller_lock.lineage).unwrap())),
            (2, Value::Record([(input, Value::Ref(note.1))].into())),
            (3, Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    let created = invoke(
        &mut owner,
        event(target, 5, SpaceVerbId::Instantiate, args, None),
    )
    .await;
    let Value::Bytes(instance) = result(&created) else {
        panic!("{created:?}")
    };
    let sender = (target.0, instance.as_slice().try_into().unwrap());
    invoke_unit(&mut owner, sender, "send", 6).await;
    assert_value(
        &rows(&mut owner, note, title, None).await,
        Value::text(&"first".into()),
    );
    let next = provider.replace(
        "handler<{},State>((_,s)=>{s.title=\"first\"",
        "handler<{name?:string},State>(({name},s)=>{s.title=name ?? \"absent\"",
    );
    let msg = SourceMessage::SavePattern {
        request_id: 7,
        space: target.0.to_vec(),
        expected_plan_hash: None,
        lock_mode: LockMode::Update,
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), next)].into(),
            lock: Some(lock.to_json().unwrap().into_bytes()),
        },
    };
    let (updated, _) =
        save_message(&mut owner, msg, options(7, Condition::ExpectedRevision(1))).await;
    assert!(
        matches!(updated, SaveResult::Accepted { .. }),
        "{updated:?}"
    );
    invoke_unit(&mut owner, sender, "send", 8).await;
    assert_value(
        &rows(&mut owner, note, title, None).await,
        Value::text(&"absent".into()),
    );
    server.stop().await;
}

#[tokio::test]
async fn branch_rehearsals_resolve_private_followed_imports_after_reopen() {
    use commonfabric_core_client::{Entity, parse_lenient};
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, PlanLock, compile_in_process,
    };
    use release_cli::{Server, did};

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let cli = release_cli::setup(root);
    let s = Server::start(root, &cli);
    let publisher = s.call(1, &["create"]);
    let source = publisher["address"].as_str().unwrap();
    let destination = s.call(1, &["create"]);
    let space = destination["address"].as_str().unwrap();
    let list = r#"
import {pattern,handler,type PatternState,type Default,UI} from '@commonfabric/pattern-language';
type Item = {title:string};
type State = {items:Default<Item[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({
    add:append(s), count:s.items.length, [UI]:<section>List</section>
}));
"#;
    let reader = r#"
import {pattern,type PatternState,type InstanceRef} from '@commonfabric/pattern-language';
interface List {count:number}
export const Reader=pattern((s:PatternState<{list:InstanceRef<List>}>)=>({size:s.list.count}));
"#;
    fs::write(root.join("list.tsx"), list).unwrap();
    fs::write(root.join("reader.ts"), reader).unwrap();
    let first = s.call(1, &["save", space, "list.tsx", "--first"]);
    let lineage = first["lineage"].as_str().unwrap();
    let app = s.call(1, &["instantiate", space, lineage]);
    let saved = s.call(1, &["save", space, "reader.ts", "--first"]);
    let consumer = saved["lineage"].as_str().unwrap();
    let lock = PlanLock::parse(saved["lock"].as_str().unwrap()).unwrap();
    let row = |value: &serde_json::Value| {
        let address = parse_lenient(value.as_str().unwrap(), None).unwrap();
        let Some(Entity::Row(id)) = address.entity() else {
            panic!("{address}")
        };
        (commonfabric_core_client::space(&address).unwrap(), *id)
    };
    let target = row(&destination["space_instance"]);
    let mut socket = socket::authenticate_url(format!("{}/ws", s.origin), 1).await;
    let binding = [(
        lock.exports.active["input:entry#Reader.list"],
        Value::Ref(row(&app["instance"]).1),
    )]
    .into();
    let frame = invoke(&mut socket, instantiate(target, &lock, binding)).await;
    assert!(matches!(result(&frame), Value::Bytes(_)));
    drop(socket);

    fs::write(root.join("list.lock"), first["lock"].as_str().unwrap()).unwrap();
    fs::write(root.join("reader.lock"), saved["lock"].as_str().unwrap()).unwrap();
    fs::write(
        root.join("heading.tsx"),
        r#"
import {pattern,type PatternState,UI} from '@commonfabric/pattern-language';
export interface Item { title:string }
export const Heading = pattern((s:PatternState<{item:Item}>)=>({[UI]:<h1>{s.item.title}</h1>}));
"#,
    )
    .unwrap();
    fs::write(
        root.join("list.tsx"),
        format!(
            "import {{type Item, Heading}} from './heading';\n{}",
            list.replace("type Item = {title:string};", "")
                .replace(
                    "count:s.items.length",
                    "count:s.items.length,total:s.items.length"
                )
                .replace(">List<", ">{s.items.map(item => <Heading item={item}/>)}<")
        ),
    )
    .unwrap();
    let next = s.call(
        1,
        &[
            "save",
            source,
            "list.tsx",
            "--first",
            "--lock",
            "list.lock",
            "--update-lock",
        ],
    );
    assert_ne!(first["sub_plans"], next["sub_plans"]);
    s.call(1, &["publish", source, lineage, "--audience", "everyone"]);
    let follow = |s: &Server<'_>, space: &str, source: &str, lineage: &str| {
        s.call(
            1,
            &[
                "follow",
                space,
                lineage,
                "--source",
                source,
                "--publisher",
                &did(1),
                "--mode",
                "review",
                "--hold-ms",
                "0",
            ],
        )
    };
    follow(&s, space, source, lineage);
    let position = s.newest_position(1, space);
    s.wake(source, lineage, &serde_json::json!({"staged":1}));
    let branch = |s: &Server<'_>, space: &str, position: &str| {
        let id = s.call(1, &["branch", space, position])["branch"].to_string();
        s.call(1, &["apply", space, lineage, "1", "--branch", &id]);
        id
    };
    let save_branch = branch(&s, space, &position);
    drop(s);
    {
        let path = release_cli::database(root, space);
        let store = commonfabric_core_store::binding::Store::open(path).unwrap();
        let [import] = next["sub_plans"].as_array().unwrap().as_slice() else {
            panic!()
        };
        let hash = commonfabric_core_ir::plan::PlanHash(
            hex::decode(import.as_str().unwrap())
                .unwrap()
                .try_into()
                .unwrap(),
        );
        assert!(store.read(|db| db.plan_bytes(hash)).unwrap().is_none());
        assert!(
            core::following::release_bytes(&store, hash)
                .unwrap()
                .is_none()
        );
    }

    let s = Server::start(root, &cli);
    let space = s.address(space);
    let source = s.address(source);

    // The page of the branch uses a plan that only the branch has.
    let list_lock = PlanLock::parse(next["lock"].as_str().unwrap()).unwrap();
    let mut socket = socket::authenticate_url(format!("{}/ws", s.origin), 1).await;
    let view = list_lock.views.active["entry#List.[UI]"];
    let on = Some(save_branch.parse().unwrap());
    let page = read(&mut socket, row(&app["instance"]), view, vec![], on).await;
    let ServerMessage::First(page) = page else {
        panic!("{page:?}")
    };
    assert_eq!(page.dictionaries.plans[..4], 2u32.to_le_bytes());
    drop(socket);

    let reader = reader
        .replace("count:number", "count:number;total:number")
        .replace("size:s.list.count", "size:s.list.total");
    fs::write(root.join("reader.ts"), &reader).unwrap();

    // A change to the interface shape changes its lock key. Keep the
    // original input identity when adding the required output.
    let compiled = compile_in_process(&CompileRequest {
        entry: "reader.ts".into(),
        modules: [("reader.ts".into(), reader)].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: commonfabric_core_compiler::LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(plan),
        ..
    } = compiled
    else {
        panic!("{compiled:?}")
    };
    fn interface(lock: &PlanLock) -> &str {
        lock.exports
            .active
            .keys()
            .find(|k| k.starts_with("interface:"))
            .unwrap()
    }
    let rename = format!(
        "exports:{}={}",
        interface(&lock),
        interface(&plan.updated_lock)
    );

    // Only the branch provider exports total. The same edit on main
    // would break the reader's binding.
    let save = [
        "save",
        &space,
        "reader.ts",
        "--revision",
        "1",
        "--lock",
        "reader.lock",
        "--update-lock",
        "--rename",
        &rename,
    ];
    let refused = s.command(1, &save).output().unwrap();
    let report: serde_json::Value = serde_json::from_slice(&refused.stdout).unwrap();
    assert_eq!(report["class"], "incompatible", "{report}");
    let rehearsed = s.call(1, &[&save[..], &["--branch", &save_branch]].concat());
    assert_eq!(rehearsed["revision"], 2, "{rehearsed}");
    s.call(
        1,
        &[
            "save",
            &source,
            "reader.ts",
            "--first",
            "--lock",
            "reader.lock",
            "--update-lock",
        ],
    );
    s.call(1, &["publish", &source, consumer, "--audience", "everyone"]);
    follow(&s, &space, &source, consumer);
    let position = s.newest_position(1, &space);
    let apply_branch = branch(&s, &space, &position);
    drop(s);

    let s = Server::start(root, &cli);
    let space = s.address(&space);
    s.wake(
        &s.address(&source),
        consumer,
        &serde_json::json!({"staged":1}),
    );
    s.call(
        1,
        &["apply", &space, consumer, "1", "--branch", &apply_branch],
    );
    assert!(
        s.call(1, &["lineages", &space])
            .to_string()
            .contains(first["plan_hash"].as_str().unwrap())
    );
}

/// Everything that a member is sent while the owner of a space, and then the
/// member, sends an event whose write, or whose refusal, depends on a value the
/// member may not read.
/// A first save gets a random lineage. The lock files of the first run, which
/// `locks` collects, give the next runs the same ones.
async fn sent_beside_a_hidden_event(
    secret: &str,
    act: &str,
    locks: &mut Vec<Vec<u8>>,
) -> Vec<(&'static str, Vec<u8>)> {
    let start = std::time::SystemTime::now();
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let private = r#"
import {pattern, handler, type PatternState, type Default, type Confidential}
    from '@commonfabric/pattern-language';
type Owner = readonly [{type: "https://commonfabric.org/cfc/atom/User"; subject: "OWNER"}];
type State = {
    notes: Default<{text:string}[],[]>;
    secret: Confidential<Default<string,"unset">, Owner>;
    marks: Confidential<Default<number,0>, Owner>;
};
const yes = handler<void,State>((_,s)=>{s.secret="yes";});
const no = handler<void,State>((_,s)=>{s.secret="no";});
const mark = handler<void,State>((_,s)=>{if(s.secret==="yes"){s.marks=s.marks+1;}});
const refuse = handler<void,State>((_,s)=>{
    if(s.secret!=="yes"){throw new Error("no");}
    s.marks=s.marks+1;
});
const note = handler<void,State>((_,s)=>{s.notes.push({text:"hello"});});
export const Page = pattern((s: PatternState<State>) => ({
    yes: yes(s), no: no(s), mark: mark(s), refuse: refuse(s), note: note(s), notes: s.notes
}));
"#
    .replace("OWNER", &did(&id(1)));
    let public = r#"
import {pattern, handler, UI, type PatternState, type Default}
    from '@commonfabric/pattern-language';
type State = {notes: Default<{text:string}[],[]>};
const note = handler<void,State>((_,s)=>{s.notes.push({text:"hello"});});
export const Page = pattern((s: PatternState<State>) => ({
    note: note(s), [UI]: <ul>{s.notes.map(n=><li>{n.text}</li>)}</ul>
}));
"#;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    let mut installed = vec![];
    for (n, source) in [(31, private.as_str()), (32, public)] {
        let held = locks.get(installed.len()).cloned();
        let first = held.is_none();
        let options = options(n, Condition::First);
        let (saved, _) = save(&mut owner, target, source, held, options).await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        if first {
            locks.push(lock.clone());
        }
        let lock = commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap())
            .unwrap();
        let mut create = instantiate(target, &lock, Default::default());
        create.client_event_id = vec![n + 10; 32];
        let created = invoke(&mut owner, create).await;
        let Value::Bytes(id) = result(&created) else {
            panic!("{created:?}")
        };
        installed.push(((target.0, id.as_slice().try_into().unwrap()), lock));
    }
    let [(hidden, first_lock), (page, second_lock)]: [(Space, _); 2] =
        installed.try_into().ok().unwrap();
    let notes = first_lock.views.active["entry#Page.notes"];
    let ui = second_lock.views.active["entry#Page.[UI]"];
    let open = || socket::authenticate_url(format!("ws://{}/ws", server.addr), 2);
    let request = |instance: Space, view, held: Option<&FirstMessage>| {
        let bytes = subscription(instance.0, instance.1, view);
        let ClientMessage::Subscribe(mut m) = ClientMessage::decode(&bytes).unwrap() else {
            panic!()
        };
        m.positions = held.map(|f| f.positions);
        m.held_plan_hashes = held
            .filter(|f| f.dictionaries.plans.len() >= 36)
            .map(|f| f.dictionaries.plans[4..36].try_into().unwrap())
            .into_iter()
            .collect();
        let options = ReadOptions {
            generation: held.map(|_| 0),
            ..Default::default()
        };
        m.encode_read(&options).unwrap()
    };
    let first = |bytes: &[u8]| {
        let ServerMessage::First(first) = ServerMessage::decode(bytes).unwrap() else {
            panic!()
        };
        first
    };

    let mut seen = vec![];
    invoke_unit(&mut owner, hidden, secret, 5).await;
    let mut list = server.connect(2).await;
    let held_list = exchange(&mut list, request(hidden, notes, None)).await;
    let (mut browser, held_page) =
        socket::subscription(open().await, page.0.to_vec(), page.1.to_vec(), false, ui).await;

    let verb = unit_event(&mut owner, hidden, act, 6).await;
    invoke(&mut owner, verb).await;
    for socket in [&mut list, &mut *browser] {
        let pushed = timeout(std::time::Duration::from_secs(1), socket.next()).await;
        assert!(pushed.is_err(), "{act}: {pushed:?}");
    }

    let held_list = first(&held_list);
    for (what, view, held) in [
        ("a new read", (hidden, notes), None),
        (
            "a list that connects again",
            (hidden, notes),
            Some(&held_list),
        ),
    ] {
        let mut socket = server.connect(2).await;
        let bytes = exchange(&mut socket, request(view.0, view.1, held)).await;
        seen.push((what, bytes));
    }
    for (what, held) in [
        ("a new page", None),
        ("a page that connects again", Some(&held_page)),
    ] {
        let mut socket = open().await;
        seen.push((what, exchange(&mut socket, request(page, ui, held)).await));
    }
    let describe = Describe {
        space: hidden.0,
        instance: hidden.1,
        request_id: 1,
    }
    .encode()
    .unwrap();
    let mut member = server.connect(2).await;
    seen.push(("the description", exchange(&mut member, describe).await));

    let mut random = vec![target.1, hidden.1, page.1];
    // The instance gives the row that holds a list its identifier. A page is
    // told the identifier of its session first.
    random.extend(ids(&held_list.rows));
    for (what, bytes) in &seen {
        if what.contains("page") {
            let first = first(bytes);
            let (length, rest) = first.dictionaries.identifiers.split_first_chunk().unwrap();
            assert_eq!(u32::from_le_bytes(*length), 32);
            random.push(rest[..32].try_into().unwrap());
            random.extend(ids(&first.rows));
        }
    }
    let mut minted = |frame: &FrameMessage| {
        for reply in &frame.replies {
            if let Outcome::Receipt(receipt) = &reply.kind
                && let Disposition::Committed { minted, .. } = &receipt.disposition
            {
                random.extend(minted.iter().map(|m| m.id));
            }
        }
    };
    for (n, instance) in [(7, hidden), (8, page)] {
        let verb = unit_event(&mut owner, instance, "note", n).await;
        minted(&invoke(&mut owner, verb).await);
    }
    seen.push(("a change of the list", receive(&mut list).await));
    // The member may not read the value, so the event is refused whatever it is.
    let verb = unit_event(&mut list, hidden, act, 10).await;
    let event = ClientMessage::Event(verb).encode().unwrap();
    seen.push((
        "the refusal of an own event that reads the value",
        exchange(&mut list, event).await,
    ));
    seen.push(("a change of the page", receive(&mut browser).await));
    let verb = unit_event(&mut member, hidden, "note", 9).await;
    let bytes = exchange(&mut member, ClientMessage::Event(verb).encode().unwrap()).await;
    minted(&FrameMessage::decode_batch(&bytes).unwrap().0);
    seen.push(("the outcome of an own event", bytes));
    server.stop().await;

    // The answers have the time at which each run gave them.
    let end = std::time::SystemTime::now();
    let ms = |t: std::time::SystemTime| {
        let since = t.duration_since(std::time::UNIX_EPOCH).unwrap();
        since.as_millis() as u64
    };
    let run = ms(start)..=ms(end);
    for (_, bytes) in &mut seen {
        for at in 0..bytes.len().saturating_sub(7) {
            let time = u64::from_le_bytes(bytes[at..at + 8].try_into().unwrap());
            if run.contains(&time) || (run.start() / 1000..=run.end() / 1000).contains(&time) {
                bytes[at..at + 8].fill(0xee);
            }
        }
        for (n, id) in random.iter().enumerate() {
            while let Some(at) = bytes.windows(32).position(|w| w == id) {
                bytes[at..at + 32].fill(0xf0 + n as u8);
            }
        }
    }
    seen
}

/// T-LABEL-25. The position of a space would show a member how many events were
/// committed between two reads, and with that whether a hidden value made one of
/// them write. An answer to a page that connects again would show the same if it
/// depended on that position.
#[tokio::test]
async fn hidden_writes_change_nothing_that_a_member_is_sent() {
    let mut locks = vec![];
    for act in ["mark", "refuse"] {
        let yes = sent_beside_a_hidden_event("yes", act, &mut locks).await;
        let no = sent_beside_a_hidden_event("no", act, &mut locks).await;
        assert_eq!(yes.len(), no.len());
        for ((what, yes), (_, no)) in yes.iter().zip(&no) {
            if let Some(at) = (0..yes.len().max(no.len())).find(|&at| yes.get(at) != no.get(at)) {
                let near = |bytes: &[u8]| {
                    bytes[at.saturating_sub(24)..]
                        .iter()
                        .take(72)
                        .copied()
                        .collect::<Vec<_>>()
                };
                panic!(
                    "{act}: {what} differs at {at}:\n{:?}\n{:?}",
                    near(yes),
                    near(no)
                );
            }
        }
    }
}

/// A space where an older compiler installed `Notes`. Two stored fields name a
/// reader, person 3. `note` receives a constant, and `copy` a value that only
/// the owner may read.
struct Notes {
    server: Server,
    owner: Socket,
    target: Space,
    app: Space,
    /// The batch that made the instance.
    position: u64,
    lock: commonfabric_core_compiler::PlanLock,
    dir: tempfile::TempDir,
}

const NOTES: &str = r#"
import {
    handler, pattern, type AnyOf, type PatternState, type Default, type Confidential, type Verb,
} from '@commonfabric/pattern-language';
type User<S> = {type: "https://commonfabric.org/cfc/atom/User"; subject: S};
type Members = readonly [AnyOf<readonly [User<"OWNER">, User<"READER">]>];
type State = {
    note: Confidential<Default<string,"empty">, Members>;
    copy: Confidential<Default<string,"empty">, Members>;
    done: Confidential<Default<boolean,false>, Members>;
};
type Output = {
    readNote: Confidential<string, Members>;
    readCopy: Confidential<string, Members>;
    isDone: Confidential<boolean, Members>;
    write: Verb<void>;
    take: Verb<void>;
    flip: Verb<void>;
};
const write = handler<void, State>((_, s) => { s.note = "a constant"; });
const take = handler<void, State>((_, s) => { s.copy = s.note; });
const flip = handler<void, State>((_, s) => { s.done = !s.done; });
export const Notes = pattern<State, Output>((s: PatternState<State>) => ({
    readNote: s.note, readCopy: s.copy, isDone: s.done,
    write: write(s), take: take(s), flip: flip(s),
}));
"#;

impl Notes {
    /// Starts a server and creates a space without a pattern. `lineage`
    /// separates the compilers of tests that run in parallel.
    async fn start(lineage: u8) -> Self {
        use commonfabric_core_compiler::PlanLock;
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
        commit(
            &mut owner,
            target,
            3,
            SpaceVerb::Grant(person(3), Role::Reader),
        )
        .await;
        Self {
            server,
            owner,
            target,
            app: target,
            position: 0,
            lock: PlanLock::new(hex::encode([lineage; 32])).unwrap(),
            dir,
        }
    }

    async fn install(
        lineage: u8,
        older: impl Fn(&mut ExecutablePlan) + Send + Sync + 'static,
    ) -> Self {
        Self::install_version(lineage, "0.0.0", older).await
    }

    /// Installs the plan of a compiler that has `version` and applies `edit`.
    async fn install_version(
        lineage: u8,
        version: &str,
        edit: impl Fn(&mut ExecutablePlan) + Send + Sync + 'static,
    ) -> Self {
        let compiler = |name: &str| other_compiler::select(name, version, edit);
        Self::install_source(lineage, NOTES, compiler).await
    }

    /// Installs what the compiler that `select` chooses makes of `source`.
    async fn install_source(lineage: u8, source: &str, select: impl FnOnce(&str)) -> Self {
        use commonfabric_core_compiler::PlanLock;
        let mut notes = Self::start(lineage).await;
        let (target, name) = (notes.target, notes.lock.lineage.clone());
        select(&name);
        let (saved, _) = notes.save(source, options(1, Condition::First)).await;
        other_compiler::clear(&name);
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        notes.lock = PlanLock::parse(std::str::from_utf8(&lock).unwrap()).unwrap();
        let args = arguments(
            &[
                (1, Value::Bytes([lineage; 32].to_vec())),
                (2, Value::Record(Default::default())),
                (3, Value::Bool(false)),
            ]
            .into(),
        )
        .unwrap();
        let frame = invoke(
            &mut notes.owner,
            event(target, 2, SpaceVerbId::Instantiate, args, None),
        )
        .await;
        let Value::Bytes(instance) = result(&frame) else {
            panic!("{frame:?}")
        };
        notes.app = (target.0, instance.as_slice().try_into().unwrap());
        let data = notes.dir.path().join("directory/data");
        notes.position = installed::batch(&sharded_path(&data, target.0).join("space.sqlite"));
        notes
    }

    async fn save(&mut self, source: &str, options: Options) -> (SaveResult, Options) {
        self.save_as(source, LockMode::Update, None, options).await
    }

    async fn save_as(
        &mut self,
        source: &str,
        lock_mode: LockMode,
        expected_plan_hash: Option<[u8; 32]>,
        options: Options,
    ) -> (SaveResult, Options) {
        let message = SourceMessage::SavePattern {
            request_id: 4,
            space: self.target.0.to_vec(),
            expected_plan_hash,
            lock_mode,
            bundle: SourceBundle {
                entry: "main.tsx".into(),
                modules: [("main.tsx".into(), people(source))].into(),
                lock: Some(self.lock.to_json().unwrap().into_bytes()),
            },
        };
        save_message(&mut self.owner, message, options).await
    }

    /// Checks the source, then saves it. Returns the message of the refusal,
    /// which has to be the same for both, or the changes that the check lists.
    async fn update(&mut self, source: &str) -> Result<Vec<String>, String> {
        self.update_without(source, &[]).await
    }

    /// The same, where `source` no longer has the uses of patterns that `retired` names.
    async fn update_without(
        &mut self,
        source: &str,
        retired: &[&str],
    ) -> Result<Vec<String>, String> {
        let [mut check, mut save] =
            [20, 21].map(|nonce| options(nonce, Condition::ExpectedRevision(1)));
        for options in [&mut check, &mut save] {
            let edits = retired.iter().map(|name| LockEdit {
                section: "derivedSites".into(),
                name: name.to_string(),
                rename_to: None,
            });
            options.edits = edits.collect();
        }
        check.check = true;
        let (checked, report) = self.save(source, check).await;
        let (saved, _) = self.save(source, save).await;
        match (checked, saved) {
            (SaveResult::Refused, SaveResult::Accepted { .. }) => {
                assert!(report.checked());
                Ok(report.report.unwrap().changes)
            }
            (SaveResult::Rejected { diagnostics }, saved) => {
                let message = diagnostics[0].message.clone();
                assert_eq!(saved, SaveResult::Rejected { diagnostics });
                Err(message)
            }
            other => panic!("{other:?}"),
        }
    }

    fn view(&self, name: &str) -> u32 {
        self.lock.views.active[&format!("entry#Notes.{name}")]
    }
}

fn people(source: &str) -> String {
    source
        .replace("OWNER", &did(&id(1)))
        .replace("READER", &did(&id(3)))
}

/// The older compiler left only the owner as a reader of each field.
fn stricter(plan: &mut ExecutablePlan) {
    let reader = did(&id(3));
    let mut changed = 0;
    for policy in plan.policies.values_mut() {
        let clauses = std::mem::take(&mut policy.confidentiality.clauses);
        for mut clause in clauses {
            let before = clause.alternatives.len();
            clause.alternatives.retain(|atom| !named(atom, &reader));
            changed += before - clause.alternatives.len();
            policy.confidentiality.clauses.insert(clause);
        }
    }
    assert_ne!(changed, 0);
}

/// The same for each view that states its readers. The fields keep theirs.
fn stricter_views(plan: &mut ExecutablePlan) {
    let relations = plan.relations.values();
    let stored = relations.flat_map(|relation| relation.fields.values());
    let stored: Vec<_> = stored
        .filter_map(|field| Some((field.floor?, plan.policies[&field.floor?].clone())))
        .collect();
    stricter(plan);
    plan.policies.extend(stored);
}

/// The older compiler dropped the declaration, so everybody could read each field.
fn looser(plan: &mut ExecutablePlan) {
    let reader = did(&id(3));
    let mut changed = 0;
    for policy in plan.policies.values_mut() {
        let clauses = &mut policy.confidentiality.clauses;
        let before = clauses.len();
        clauses.retain(|clause| !clause.alternatives.iter().any(|atom| named(atom, &reader)));
        changed += before - clauses.len();
    }
    assert_ne!(changed, 0);
}

fn named(atom: &PolicyAtom, person: &str) -> bool {
    atom.parameters
        .iter()
        .any(|parameter| matches!(parameter, AtomParameter::Principal { value } if *value == person.into()))
}

const PUBLIC_NOTE: (&str, &str) = (
    r#"note: Confidential<Default<string,"empty">, Members>"#,
    r#"note: Default<string,"empty">"#,
);

#[tokio::test]
async fn a_label_that_the_runtime_loosened_reaches_stored_rows_and_spares_carried_labels() {
    let mut notes = Notes::install(81, stricter).await;
    let (note, copy) = (notes.view("readNote"), notes.view("readCopy"));
    let app = notes.app;
    invoke_unit(&mut notes.owner, app, "write", 5).await;
    invoke_unit(&mut notes.owner, app, "take", 6).await;
    let mut reader = notes.server.connect(3).await;
    for view in [note, copy] {
        assert_hidden(&mut reader, app, view).await;
    }

    let edited = format!("{NOTES}// edited\n");
    let changes = notes.update(&edited).await.unwrap();
    assert!(!changes.is_empty());
    assert!(
        changes
            .iter()
            .all(|c| c.contains("LoosenedConfidentiality") && c.ends_with("(runtime update)")),
        "{changes:?}"
    );

    // Both fields were written before the save. The constant has no label of its
    // own. The copy carries the label that its source had when it was read.
    let mut reader = notes.server.connect(3).await;
    assert_value(
        &rows(&mut reader, app, note, None).await,
        Value::text(&"a constant".into()),
    );
    assert_hidden(&mut reader, app, copy).await;
    assert_value(
        &rows(&mut notes.owner, app, copy, None).await,
        Value::text(&"a constant".into()),
    );
    notes.server.stop().await;
}

#[tokio::test]
async fn a_save_that_loosens_a_label_in_its_source_is_refused_after_a_runtime_update_too() {
    let public = NOTES.replace(PUBLIC_NOTE.0, PUBLIC_NOTE.1);
    let mut same = Notes::install(82, |_| {}).await;
    let mut both = Notes::install(83, stricter).await;
    for notes in [&mut same, &mut both] {
        let message = notes.update(&public).await.unwrap_err();
        assert!(
            message.starts_with("LoosenedConfidentiality(Field("),
            "{message}"
        );
        assert!(!message.contains("compiler"), "{message}");
    }
    same.server.stop().await;
    both.server.stop().await;
}

/// An older compiler, as after a rollback of the server, does not undo what the
/// newer one tightened.
#[tokio::test]
async fn a_save_by_an_older_compiler_keeps_the_labels_of_a_newer_one() {
    let mut notes = Notes::install_version(87, "1000000", stricter).await;
    let edited = format!("{NOTES}// edited\n");
    let message = notes.update(&edited).await.unwrap_err();
    assert!(
        message.starts_with("LoosenedConfidentiality(")
            && message.contains("because a newer compiler made that plan"),
        "{message}"
    );
    notes.server.stop().await;
}

/// A pattern that `Notes` can embed.
const CARD: &str = r#"
type Shown = { shown: Confidential<string, Members> };
const Card = pattern<{ text: Confidential<string, Members> }, Shown>((s) => ({
    shown: s.text, [UI]: <b>{s.text}</b>,
}));
"#;

/// A pattern that puts `Card` in another place.
const FRAME: &str = r#"
const Frame = pattern((s: PatternState<{ text: Confidential<string, Members> }>) => ({
    [UI]: <section><Card text={s.text} /></section>,
}));
"#;

const NEVER_RELAX: &str = r#"}), { runtimeUpdates: "never-relax" });"#;

/// `Notes` with the patterns `declared`, of which its page shows `used`.
fn embedding(declared: &str, used: &str) -> String {
    let view = format!("flip: flip(s), [UI]: <main><{used} text={{s.note}} /></main>,");
    NOTES
        .replace("handler, pattern,", "handler, pattern, UI,")
        .replace(
            "export const Notes",
            &format!("{declared}export const Notes"),
        )
        .replace("flip: flip(s),", &view)
}

fn runtime_updates(space: Space, lineage: u8, never_relax: bool, nonce: u8) -> EventMessage {
    let lineage = Value::Bytes([lineage; 32].to_vec());
    let args = arguments(&[(1, lineage), (2, Value::Bool(never_relax))].into()).unwrap();
    event(space, nonce, SpaceVerbId::RuntimeUpdates, args, None)
}

/// T-LIFE-32. Only the compiler loosened something: a label of stored rows, that of a
/// view, or one of an embedded pattern. An owner states that this waits for an owner.
#[tokio::test]
async fn a_save_does_not_loosen_what_an_owner_keeps_from_runtime_updates() {
    let embedded = embedding(CARD, "Card");
    for (lineage, source) in [(95, NOTES), (96, NOTES), (97, &embedded)] {
        let older = |name: &str| match lineage {
            95 => other_compiler::select(name, "0.0.0", stricter),
            96 => other_compiler::select(name, "0.0.0", stricter_views),
            _ => other_compiler::select_linked(name, "0.0.0", stricter),
        };
        let mut notes = Notes::install_source(lineage, source, older).await;
        let edited = format!("{source}// edited\n");
        let state = runtime_updates(notes.target, lineage, true, 5);
        let withdraw = runtime_updates(notes.target, lineage, false, 6);

        let mut reader = notes.server.connect(3).await;
        let reply = invoke(&mut reader, state.clone()).await;
        let refusal = cross_space_verbs::refused(&reply.replies[0].kind);
        assert_eq!(refusal, Some(ReasonClass::Role(Role::Owner)), "{reply:?}");

        assert_eq!(result(&invoke(&mut notes.owner, state).await), &Value::Unit);
        assert_hidden(&mut reader, notes.target, 8).await;
        let statements = rows(&mut reader, notes.target, 19, None).await;
        assert_eq!(ids(&statements), vec![[lineage; 32]]);
        let mut held = vec![(edited.clone(), vec![])];
        if lineage == 97 {
            // The same pattern in another place is no way past the statement.
            let moved = embedding(&format!("{CARD}{FRAME}"), "Frame");
            held.push((moved, vec!["entry#Notes/apply:entry#Card"]));
        }
        for (next, retired) in held {
            let message = notes.update_without(&next, &retired).await.unwrap_err();
            assert!(
                message
                    .starts_with("The compiler and not the source changed this: confidentiality")
                    && message.contains("An owner states"),
                "{lineage}: {message}"
            );
        }

        let reply = invoke(&mut notes.owner, withdraw).await;
        assert_eq!(result(&reply), &Value::Unit);
        let mut reader = notes.server.connect(3).await;
        assert!(ids(&rows(&mut reader, notes.target, 19, None).await).is_empty());
        let changes = notes.update(&edited).await.unwrap();
        assert!(
            changes.iter().all(|c| c.ends_with("(runtime update)")),
            "{lineage}: {changes:?}"
        );
        notes.server.stop().await;
    }
}

/// T-LIFE-32. An agent has its person's access, so it makes the statement when the
/// owner tells it to. All members see the statement. A session that stated a bound on
/// what it reads therefore cannot change it (IDENT-26).
#[tokio::test]
async fn an_agent_of_an_owner_forbids_runtime_relaxations_unless_its_reads_are_bounded() {
    let older = |name: &str| other_compiler::select(name, "0.0.0", stricter);
    let mut notes = Notes::install_source(99, NOTES, older).await;
    let start = now() / 1000 * 1000;
    let link = Delegation::issue(
        &key(1),
        key(3).did().clone(),
        Some(key(99).did().clone()),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    );
    let link = link.unwrap().encode().unwrap();
    let bounded = Scope {
        reads: Some(vec![key(1).did().clone()]),
        ..Scope::ALL
    };
    let edited = format!("{NOTES}// edited\n");
    for (scope, never_relax, nonce) in [(None, true, 5), (Some(bounded), false, 6)] {
        let refused = scope.is_some();
        let scope = scope.map(|scope| scope.encode().unwrap());
        let (mut agent, control) = notes.server.scoped(3, vec![link.clone()], scope).await;
        assert!(matches!(control, Control::Welcome { .. }), "{control:?}");
        let state = runtime_updates(notes.target, 99, never_relax, nonce);
        let reply = invoke(&mut agent, state).await;
        if refused {
            let refusal = cross_space_verbs::refused(&reply.replies[0].kind);
            assert_eq!(refusal, Some(ReasonClass::Label), "{reply:?}");
        } else {
            assert_eq!(result(&reply), &Value::Unit);
        }
        let message = notes.update(&edited).await.unwrap_err();
        assert!(message.contains("An owner states"), "{message}");
    }
    notes.server.stop().await;
}

/// T-LIFE-32. The source states it. A next version cannot drop the statement and take
/// what the compiler loosened. It can state the stricter label itself.
#[tokio::test]
async fn a_save_does_not_loosen_what_the_source_keeps_from_runtime_updates() {
    let stated = NOTES.replace("}));", NEVER_RELAX);
    assert_ne!(stated, NOTES);
    let older = |name: &str| other_compiler::select(name, "0.0.0", stricter);
    let mut notes = Notes::install_source(98, &stated, older).await;
    let edited = format!("{stated}// edited\n");
    for next in [edited.as_str(), NOTES] {
        let message = notes.update(next).await.unwrap_err();
        assert!(
            message.starts_with("The compiler and not the source changed this: confidentiality")
                && message.contains("The source states")
                && !message.contains("allow"),
            "{message}"
        );
    }
    let state = runtime_updates(notes.target, 98, true, 5);
    assert_eq!(result(&invoke(&mut notes.owner, state).await), &Value::Unit);
    let message = notes.update(&edited).await.unwrap_err();
    assert!(
        message.contains("The source and an owner state"),
        "{message}"
    );

    let both = r#"readonly [User<"OWNER">, User<"READER">]"#;
    let strict = stated.replace(both, r#"readonly [User<"OWNER">]"#);
    assert_ne!(strict, stated);
    notes.update(&strict).await.unwrap();
    notes.server.stop().await;
}

/// T-LIFE-32. Only the source of the embedded pattern states it, and the pattern that
/// embeds it changed nothing.
#[tokio::test]
async fn a_statement_in_an_embedded_pattern_holds_where_another_one_shows_it() {
    let source = embedding(&CARD.replace("}));", NEVER_RELAX), "Card");
    let older = |name: &str| other_compiler::select_linked(name, "0.0.0", stricter);
    let mut notes = Notes::install_source(94, &source, older).await;
    let message = notes
        .update(&format!("{source}// edited\n"))
        .await
        .unwrap_err();
    assert!(message.contains("The source states"), "{message}");
    // Without the embedded pattern nothing is left of what the compiler loosened.
    notes.update(NOTES).await.unwrap();
    notes.server.stop().await;
}

/// T-LIFE-32. A server that went back to an older compiler cannot tell what this one
/// loosens. The save goes through and says so.
#[tokio::test]
async fn a_save_says_where_it_could_not_check_what_the_compiler_loosened() {
    let mut notes = Notes::install_version(92, "1000000", stricter_views).await;
    let edited = format!("{NOTES}// edited\n");
    for stated in [false, true] {
        if stated {
            let state = runtime_updates(notes.target, 92, true, 5);
            assert_eq!(result(&invoke(&mut notes.owner, state).await), &Value::Unit);
        }
        let mut check = options(20, Condition::ExpectedRevision(1));
        check.check = true;
        let (_, report) = notes.save(&edited, check).await;
        assert!(report.checked());
        let notices = report.check_notices.iter();
        let notices: Vec<_> = notices.filter(|n| n.rule == "never-relax").collect();
        assert_eq!(notices.len(), usize::from(stated), "{notices:?}");
        assert!(notices.iter().all(|n| {
            n.message
                .contains("because a newer compiler made that plan")
        }));
    }
    let last = options(21, Condition::ExpectedRevision(1));
    let (saved, _) = notes.save(&edited, last).await;
    let SaveResult::Accepted { diagnostics, .. } = saved else {
        panic!("{saved:?}")
    };
    assert!(diagnostics.iter().any(|d| d.rule == "never-relax"));
    notes.server.stop().await;
}

/// T-LIFE-32. A branch rehearsed the update before an owner stated that none may
/// loosen the pattern. Neither its merge nor a new rehearsal gets past that.
#[tokio::test]
async fn a_rehearsal_and_a_merge_keep_what_an_owner_states() {
    let mut notes = Notes::install(93, stricter).await;
    let target = notes.target;
    let mut branches = vec![];
    for nonce in [3, 4] {
        let base = one(notes.position.to_le_bytes());
        let fork = event(target, nonce, SpaceVerbId::Branch, base, None);
        let Value::Bytes(id) = result(&invoke(&mut notes.owner, fork).await).clone() else {
            panic!()
        };
        branches.push(id);
    }
    let edited = format!("{NOTES}// edited\n");
    let on_branch = |id: &[u8], nonce| {
        let mut options = options(nonce, Condition::ExpectedRevision(1));
        options.branch = Some(u64::from_le_bytes(id.try_into().unwrap()));
        options
    };
    let (rehearsed, _) = notes.save(&edited, on_branch(&branches[0], 5)).await;
    assert!(
        matches!(rehearsed, SaveResult::Accepted { .. }),
        "{rehearsed:?}"
    );
    let state = runtime_updates(target, 93, true, 6);
    assert_eq!(result(&invoke(&mut notes.owner, state).await), &Value::Unit);

    let branch = u64::from_le_bytes(branches[0].as_slice().try_into().unwrap());
    let view = rows(&mut notes.server.connect(1).await, target, 8, Some(branch)).await;
    let edits = commonfabric_core_protocol::payload::decode_projection(&view, false).unwrap();
    assert!(edits.values().flatten().any(|edit| {
        let commonfabric_core_protocol::payload::Edit::Update { fields, .. } = edit else {
            return false;
        };
        fields
            .get(&10)
            .and_then(Option::as_ref)
            .and_then(|f| f.value.as_ref())
            == Some(&commonfabric_core_store::schema::Value::Bool(true))
    }));

    let (refused, _) = notes.save(&edited, on_branch(&branches[1], 7)).await;
    let SaveResult::Rejected { diagnostics } = refused else {
        panic!("{refused:?}")
    };
    let message = &diagnostics[0].message;
    assert!(message.contains("An owner states"), "{message}");
    let merge = event(
        target,
        8,
        SpaceVerbId::Merge,
        one(branches[0].clone()),
        None,
    );
    let merged = invoke(&mut notes.owner, merge).await;
    assert_merge(result(&merged), &[Some(ReasonClass::Invalid)]);
    notes.server.stop().await;
}

/// The server cannot compile a source that it cannot read. A save on a branch
/// does not need that source, and is then judged by the installed plan.
#[tokio::test]
async fn a_damaged_source_record_does_not_stop_a_save_on_a_branch() {
    let mut notes = Notes::install_version(89, "0.0.0", |_| {}).await;
    let base = one(notes.position.to_le_bytes());
    let fork = event(notes.target, 3, SpaceVerbId::Branch, base, None);
    let Value::Bytes(branch) = result(&invoke(&mut notes.owner, fork).await).clone() else {
        panic!()
    };
    notes.server.stop().await;
    let database =
        sharded_path(&notes.dir.path().join("directory/data"), notes.target.0).join("space.sqlite");
    let damaged = rusqlite::Connection::open(database)
        .unwrap()
        .execute(
            "UPDATE plans SET bundle_hash = zeroblob(32) WHERE bundle_hash IS NOT NULL",
            [],
        )
        .unwrap();
    assert_ne!(damaged, 0);
    notes.server = Server::start(notes.dir.path(), 99).await;
    notes.owner = notes.server.connect(1).await;

    let on_branch = |n| {
        let mut options = options(n, Condition::ExpectedRevision(1));
        options.branch = Some(u64::from_le_bytes(branch.as_slice().try_into().unwrap()));
        options
    };
    let loosened = NOTES.replace(PUBLIC_NOTE.0, PUBLIC_NOTE.1);
    let (refused, _) = notes.save(&loosened, on_branch(4)).await;
    let SaveResult::Rejected { diagnostics } = refused else {
        panic!("{refused:?}")
    };
    let message = &diagnostics[0].message;
    assert!(
        message.starts_with("LoosenedConfidentiality(")
            && message.contains("because that plan is not known to come from its source"),
        "{message}"
    );
    let edited = format!("{NOTES}// edited\n");
    let (saved, _) = notes.save(&edited, on_branch(5)).await;
    assert!(matches!(saved, SaveResult::Accepted { .. }), "{saved:?}");
    notes.server.stop().await;
}

/// An older compiler wrote the lock of the fixture. It numbers requests by their
/// order (PLAN-12). A save then gives them names, and its labels are judged as
/// in other saves.
#[tokio::test]
async fn a_runtime_update_of_a_lock_with_numbers_is_no_loosening_by_the_source() {
    let source = include_str!("fixtures/numbered-lock/main.tsx");
    let numbered = include_str!("fixtures/numbered-lock/root.lock");
    let mut notes = Notes::start(88).await;
    notes.lock = commonfabric_core_compiler::PlanLock::parse(numbered).unwrap();
    assert!(notes.lock.numbers_sites());

    // A space can start with the source, the lock and the plan of another one.
    let name = notes.lock.lineage.clone();
    other_compiler::select(&name, "0.0.0", stricter);
    let first = || options(1, Condition::First);
    let start = notes.save_as(source, LockMode::Check, Some([0; 32]), first());
    let (SaveResult::Mismatch { plan_hash, .. }, _) = start.await else {
        panic!("the claim does not match")
    };
    let start = notes.save_as(source, LockMode::Check, Some(plan_hash), first());
    let (started, _) = start.await;
    other_compiler::clear(&name);
    let SaveResult::Accepted { lock, .. } = started else {
        panic!("{started:?}")
    };
    let stored = commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(&lock).unwrap());
    assert_eq!(stored.unwrap(), notes.lock);

    let loosened = source.replace(
        r#"note: Confidential<Default<string, "empty">, Members>"#,
        r#"note: Default<string, "empty">"#,
    );
    assert_ne!(loosened, source);
    let message = notes.update(&loosened).await.unwrap_err();
    assert!(
        message.starts_with("LoosenedConfidentiality(Field(") && !message.contains("compiler"),
        "{message}"
    );
    let changes = notes.update(&format!("{source}// edited\n")).await.unwrap();
    assert!(
        changes.iter().any(|c| c.ends_with("(runtime update)")),
        "{changes:?}"
    );
    notes.server.stop().await;
}

#[tokio::test]
async fn a_label_that_the_runtime_tightened_closes_stored_rows() {
    let mut notes = Notes::install(84, looser).await;
    let (app, view) = (notes.app, notes.view("readNote"));
    invoke_unit(&mut notes.owner, app, "write", 5).await;
    let mut reader = notes.server.connect(3).await;
    let mut stranger = notes.server.connect(4).await;
    commit(
        &mut notes.owner,
        notes.target,
        6,
        SpaceVerb::Grant(person(4), Role::Reader),
    )
    .await;
    let written = Value::text(&"a constant".into());
    for socket in [&mut reader, &mut stranger] {
        assert_value(&rows(socket, app, view, None).await, written.clone());
    }
    let changes = notes.update(&format!("{NOTES}// edited\n")).await.unwrap();
    assert!(!changes.is_empty());
    assert!(
        changes
            .iter()
            .all(|c| c.contains("TightenedConfidentiality") && c.ends_with("(runtime update)")),
        "{changes:?}"
    );
    let mut reader = notes.server.connect(3).await;
    assert_value(&rows(&mut reader, app, view, None).await, written);
    let mut stranger = notes.server.connect(4).await;
    assert_hidden(&mut stranger, app, view).await;
    notes.server.stop().await;
}

#[tokio::test]
async fn a_rehearsal_and_its_merge_judge_a_label_as_a_save_does() {
    let public = NOTES.replace(PUBLIC_NOTE.0, PUBLIC_NOTE.1);
    let mut notes = Notes::install(85, stricter).await;
    let (app, target) = (notes.app, notes.target);
    let base = one(notes.position.to_le_bytes());
    let fork = event(target, 3, SpaceVerbId::Branch, base, None);
    let Value::Bytes(branch) = result(&invoke(&mut notes.owner, fork).await).clone() else {
        panic!()
    };
    let on_branch = |n, revision| {
        let mut options = options(n, Condition::ExpectedRevision(revision));
        options.branch = Some(u64::from_le_bytes(branch.as_slice().try_into().unwrap()));
        options
    };
    let (refused, _) = notes.save(&public, on_branch(4, 1)).await;
    assert!(
        matches!(refused, SaveResult::Rejected { .. }),
        "{refused:?}"
    );
    let edited = format!("{NOTES}// edited\n");
    let (_, options) = notes.save(&edited, on_branch(5, 1)).await;
    let changes = options.report.unwrap().changes;
    assert!(!changes.is_empty());
    assert!(changes.iter().all(|c| c.ends_with("(runtime update)")));

    // The branch now holds a version of its own. Both of its plans come from
    // this compiler, so a second edit needs no other basis.
    let again = format!("{NOTES}// edited twice\n");
    let (rehearsed, options) = notes.save(&again, on_branch(6, 2)).await;
    assert!(
        matches!(rehearsed, SaveResult::Accepted { .. }),
        "{rehearsed:?}"
    );
    assert_eq!(options.report.unwrap().changes, [] as [String; 0]);

    let merge = event(target, 7, SpaceVerbId::Merge, one(branch.clone()), None);
    let merged = invoke(&mut notes.owner, merge).await;
    assert_merge(result(&merged), &[None, None]);
    invoke_unit(&mut notes.owner, app, "write", 8).await;
    let mut reader = notes.server.connect(3).await;
    assert_value(
        &rows(&mut reader, app, notes.view("readNote"), None).await,
        Value::text(&"a constant".into()),
    );
    notes.server.stop().await;
}

/// A value that a handler computed from the field itself carries the label that
/// the field had. The runtime update does not remove that label, so the handler
/// cannot store its next result in the field, and the reader sees nothing.
#[tokio::test]
async fn a_value_written_back_before_the_runtime_opens_a_field_stays_closed() {
    let mut notes = Notes::install(86, stricter).await;
    let (app, done) = (notes.app, notes.view("isDone"));
    for nonce in [5, 6] {
        invoke_unit(&mut notes.owner, app, "flip", nonce).await;
    }
    let changes = notes.update(&format!("{NOTES}// edited\n")).await.unwrap();
    assert!(changes.iter().all(|c| c.ends_with("(runtime update)")));

    let flip = unit_event(&mut notes.owner, app, "flip", 7).await;
    let frame = invoke(&mut notes.owner, flip).await;
    let Outcome::Receipt(receipt) = &frame.replies[0].kind else {
        panic!("{frame:?}")
    };
    assert!(
        matches!(
            &receipt.disposition,
            Disposition::Refused { reason } if reason.class() == ReasonClass::Label
        ),
        "{receipt:?}"
    );
    let shown = rows(&mut notes.owner, app, done, None).await;
    assert_value(&shown, Value::Bool(false));
    let mut reader = notes.server.connect(3).await;
    assert_hidden(&mut reader, app, done).await;
    notes.server.stop().await;
}

async fn until_shown(socket: &mut Socket, app: Space, view: u32, value: Value) {
    let shown = async {
        while !contains_value(&rows(socket, app, view, None).await, value.clone()) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    };
    let limit = std::time::Duration::from_secs(60);
    tokio::time::timeout(limit, shown).await.expect("the value");
}

/// An author can let a request continue the row of a removed one with a rename
/// in the lock (PLAN-12). The state on such a row keeps the readers it had, in
/// later saves too.
#[tokio::test]
async fn a_request_on_the_row_of_another_one_opens_that_row_to_nobody() {
    use commonfabric_core_compiler::PlanLock;
    let secret = (
        "const:hidden/once:keep",
        "const hidden = once(store, {text: s.secret});",
    );
    let public = (
        "const:open/once:say",
        r#"const open = once(speak, {text: "hello"});"#,
    );
    let source = |(name, request): (&str, &str)| {
        let state = if name.contains("open") {
            "open"
        } else {
            "hidden"
        };
        format!(
            r#"
import {{
    handler, once, pattern, type Confidential, type CurrentPrincipal, type Default, type PatternState,
}} from '@commonfabric/pattern-language';
type User = {{type: "https://commonfabric.org/cfc/atom/User"; subject: CurrentPrincipal}};
type Private = Confidential<Default<string, "">, readonly [User]>;
type State = {{secret: Private; kept: Private; log: Default<string, "">}};
const keep = handler<{{text: string}}, State>(({{text}}, s) => {{ s.kept = text; }});
const say = handler<{{text: string}}, State>(({{text}}, s) => {{ s.log = `${{s.log}}${{text}}`; }});
const touch = handler<void, State>((_, s) => {{ s.log = "touched"; }});
const hide = handler<void, State>((_, s) => {{ s.secret = "a secret"; }});
export const Requests = pattern((s: PatternState<State>) => {{
    const store = keep(s);
    const speak = say(s);
    {request}
    return {{store, speak, touch: touch(s), hide: hide(s), state: {state}.pending ? "waits" : "done"}};
}});
"#
        )
    };
    let done = || Value::text(&"done".into());
    // For a person who may not know that the request was sent (LANG-136).
    let waits = || Value::text(&"waits".into());
    for (n, first, second, write) in [
        (10, secret, public, true),
        (11, public, secret, true),
        (12, public, secret, false),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let server = Server::start(dir.path(), 99).await;
        let mut owner = server.connect(1).await;
        let target = (id(n), create(&mut owner, &genesis(n, 1, 7)).await);
        let join = SpaceVerb::Grant(person(3), Role::Reader);
        commit(&mut owner, target, 3, join).await;
        let new = options(1, Condition::First);
        let (saved, _) = save(&mut owner, target, &source(first), None, new).await;
        let SaveResult::Accepted { lock, .. } = saved else {
            panic!("{saved:?}")
        };
        let lock = String::from_utf8(lock).unwrap();
        let lineage = PlanLock::parse(&lock).unwrap();
        let state = lineage.views.active["entry#Requests.state"];
        let frame = invoke(
            &mut owner,
            instantiate(target, &lineage, Default::default()),
        )
        .await;
        let Value::Bytes(instance) = result(&frame) else {
            panic!("{frame:?}")
        };
        let app = (target.0, instance.as_slice().try_into().unwrap());
        // A write starts the request. Touch the log to leave the secret
        // at its default in the case without a writer.
        let start = if write { "hide" } else { "touch" };
        invoke_unit(&mut owner, app, start, 5).await;
        until_shown(&mut owner, app, state, done()).await;

        // The first save makes the request continue the row. The third gives the
        // request a new key, so that it runs again.
        let mut lock = lock.replace(first.0, second.0);
        for revision in [1, 2, 3] {
            let request = match revision {
                3 => second.1.replace("});", "}, \"again\");"),
                _ => second.1.to_owned(),
            };
            let mut reader = server.connect(3).await;
            // A stored input can itself be private. Otherwise the reader
            // sees a private call as pending, even after a rename.
            if write && (if revision == 1 { first } else { second }) == secret {
                assert_hidden(&mut reader, app, state).await;
            } else if first == secret {
                assert_value(&rows(&mut reader, app, state, None).await, waits());
            } else {
                assert_value(&rows(&mut reader, app, state, None).await, done());
            }
            let message = SourceMessage::SavePattern {
                request_id: 4,
                space: target.0.to_vec(),
                expected_plan_hash: None,
                lock_mode: LockMode::Update,
                bundle: SourceBundle {
                    entry: "main.tsx".into(),
                    modules: [(
                        "main.tsx".into(),
                        format!("{}// {revision}\n", source((second.0, &request))),
                    )]
                    .into(),
                    lock: Some(lock.into_bytes()),
                },
            };
            let edit = options(5 + revision as u8, Condition::ExpectedRevision(revision));
            let (saved, report) = save_message(&mut owner, message, edit).await;
            let SaveResult::Accepted { lock: next, .. } = saved else {
                panic!("{saved:?} {report:?}")
            };
            lock = String::from_utf8(next).unwrap();
            let verb = if revision == 3 { "hide" } else { start };
            invoke_unit(&mut owner, app, verb, 8 + revision as u8).await;
            until_shown(&mut owner, app, state, done()).await;
        }
        // The new run has a row of its own, with the label of its own input.
        let mut reader = server.connect(3).await;
        if second == secret {
            assert_hidden(&mut reader, app, state).await;
        } else {
            assert_value(&rows(&mut reader, app, state, None).await, done());
        }
        server.stop().await;
    }
}

#[allow(dead_code)]
#[path = "support/bundle.rs"]
mod bundle;
#[allow(dead_code)]
#[path = "support/gesture.rs"]
mod gesture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[path = "support/referenced_rows.rs"]
mod referenced_rows;
#[path = "../../exec/tests/support/wrapped_fields.rs"]
mod wrapped_fields;
