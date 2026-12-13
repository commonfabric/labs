//! Live directory sessions exercise administration, sharing and scope.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{
    administration::{Condition, Options},
    session::{ClientKind, Control, Open},
    source::{LockMode, SourceBundle, SourceMessage},
    space::{arguments, invitation_arguments},
};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{Delegation, DelegationId, Kind, MlDsa65Did, Scope, Target};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_server::{
    HostResult,
    auth::{Auth, PROTOCOL, did},
    directory::CreationPolicy,
    http::serve_directory,
    lifecycle::{
        SessionConfig,
        chain::{Policy, Revocations},
        open_bytes,
    },
    protocol::*,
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
    let server = Server::start(dir.path(), 99).await;
    let (mut s, target) = setup(&server).await;
    let (lock, hash) = install(&mut s, target).await;
    let text = format!("// edited\n{SOURCE}");
    let mut check = options(2, Condition::ExpectedRevision(1));
    check.check = true;
    let (_, o) = save(&mut s, target, &text, Some(lock.clone()), check).await;
    assert!(o.check);
    assert_eq!(o.report.unwrap().refusal, None);
    let (result, o) = save(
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
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut s = server.connect(1).await;
    let replay = save(
        &mut s,
        target,
        "invalid source",
        None,
        options(2, Condition::ExpectedRevision(1)),
    )
    .await;
    assert_eq!(replay, (result, o));
    let (_, o) = save(
        &mut s,
        target,
        SOURCE,
        Some(lock),
        options(5, Condition::ExpectedPlan(hash)),
    )
    .await;
    assert_eq!(o.revision, Some(3));
    server.stop().await;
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

async fn read(
    s: &mut Socket,
    target: Space,
    view: u32,
    parameters: Vec<u8>,
    branch: Option<u64>,
) -> ServerMessage {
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
    ServerMessage::decode(&exchange(s, bytes).await).unwrap()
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
    assert!(matches!(
        read(&mut guest, target, 5, preview, None).await,
        ServerMessage::First(_)
    ));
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
        addressee: None,
        secret: Some(&secret),
        ..terms
    });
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
    let mut stranger = server.connect(4).await;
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
    assert!(matches!(
        result(
            &invoke(
                &mut stranger,
                event(target, 11, SpaceVerbId::Redeem, args, None)
            )
            .await
        ),
        Value::Record(_)
    ));
    let withdraw = event(target, 3, SpaceVerbId::Withdraw, one(invitation), None);
    assert_eq!(result(&invoke(&mut owner, withdraw).await), &Value::Unit);
    commit(&mut owner, target, 4, SpaceVerb::Revoke(person(3))).await;
    assert!(matches!(
        read(&mut guest, target, 2, vec![], None).await,
        ServerMessage::Refusal(_)
    ));
    server.stop().await;
}

#[tokio::test]
async fn administration_branch_and_reviewed_recovery() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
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
        address: format!("cf://{}/{}/~space", server.addr, did(&target.0)),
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
    assert_eq!(frame.deltas[0].positions.space, 1);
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
    let mut check = options(
        7,
        Condition::ExpectedPlan(reply.report.unwrap().plan_hash.unwrap()),
    );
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
    let challenge = nonce(&mut owner, target.0, SpaceVerbId::Recover).await;
    let invalid = one(u64::MAX.to_le_bytes());
    let proof = evidence(1, target.0, SpaceVerbId::Recover, &invalid, challenge);
    let denied = event(target, 12, SpaceVerbId::Recover, invalid, Some(proof));
    assert!(matches!(
        invoke(&mut owner, denied).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    let proof = evidence(1, target.0, SpaceVerbId::Recover, &args, challenge);
    let mut recover = event(target, 6, SpaceVerbId::Recover, args, Some(proof));
    assert_eq!(
        result(&invoke(&mut owner, recover.clone()).await),
        &Value::Unit
    );
    recover.client_event_id = vec![13; 32];
    assert!(matches!(
        invoke(&mut owner, recover).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
    server.stop().await;
}

#[tokio::test]
async fn authority_is_rechecked_for_every_directory_request() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (_owner, target) = setup(&server).await;
    let (_issuer, Control::Welcome { token, .. }) = server.open(1, vec![]).await else {
        panic!()
    };
    for kind in [Kind::Represents, Kind::ActsFor] {
        let start = now();
        let link = Delegation::issue(
            &key(1),
            key(2).did().clone(),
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
            let data = dir
                .path()
                .join("directory/data")
                .join(hex::encode(target.0));
            let proof = fs::read_dir(data)
                .unwrap()
                .flatten()
                .map(|e| e.path())
                .find(|p| p.extension().is_some_and(|e| e == "provenance"))
                .unwrap();
            let proof: serde_json::Value =
                serde_json::from_slice(&fs::read(proof).unwrap()).unwrap();
            assert_eq!(proof["delegations"], serde_json::json!([link.id]));
            assert_eq!(proof["issuer"], serde_json::json!(id(1)));
            assert_eq!(proof["principal"], serde_json::json!(id(2)));
        }
        let revoke = commonfabric_core_identity::Revocation::sign(
            &key(1),
            key(1).did().clone(),
            Target::Id(link.id),
        )
        .unwrap();
        server.sessions.revoke(&token, &revoke).unwrap();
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
        subscribe(&mut s, target, 1).await;
        assert!(matches!(
            read(&mut s, target, 3, vec![], None).await,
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
type State = {items:Default<{title:string}[],[]>};
const add = handler<{},State>((_,s)=>{s.items.push({title:"sent"});});
const edit = handler<{},State>((_,s)=>{s.items.push({title:"edited"});});
export const List = pattern((s:PatternState<State>)=>({
  edit:edit(s),add:add(s),count:s.items.length,verbRoles:{edit:"writer",add:"sender"}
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
    assert_eq!(export("edit").requirements, ["writer"]);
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
    let scope = Scope {
        role: Ceiling::Reader,
        reads: Some(vec![]),
        ..Scope::ALL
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
            .filter_map(|e| e.callable.as_ref())
            .all(|c| *c == commonfabric_core_abi::describe::Callable::DoesNotMeet)
    );
    assert!(matches!(
        read(&mut limited, app, export("count").id, vec![], None).await,
        ServerMessage::First(_)
    ));
    assert!(matches!(
        invoke(&mut limited, call(6, "edit")).await.outcomes[0].kind,
        Outcome::Refused { .. }
    ));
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
    assert!(matches!(
        read(&mut owner, app, export("count").id, vec![], None).await,
        ServerMessage::First(_)
    ));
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
    let data = dir
        .path()
        .join("directory/data")
        .join(hex::encode(target.0));
    let record = data.join(format!("receipt-{}", hex::encode(digest)));
    let start = now();
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (mut device, control) = server.open(2, vec![link.encode().unwrap()]).await;
    assert!(matches!(control, Control::Welcome { .. }));
    // The provenance rename follows the instance sync and precedes the index.
    let proof = record.with_extension("provenance");
    fs::create_dir(&proof).unwrap();
    let reply = exchange(
        &mut device,
        ClientMessage::Event(m.clone()).encode().unwrap(),
    )
    .await;
    assert!(
        matches!(
            Control::decode(&reply),
            Some(Control::Closing {
                reason: commonfabric_core_abi::session::Closing::Restart,
                ..
            })
        ),
        "{:?}",
        FrameMessage::decode_batch(&reply)
    );
    server.stop().await;
    assert!(!record.exists());
    fs::remove_dir(&proof).unwrap();
    let committed = {
        let store =
            commonfabric_core_store::binding::Store::open(data.join("space.sqlite")).unwrap();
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
    assert!(proof.is_file());
    let retry = invoke(&mut owner, m).await;
    assert_eq!(retry.replies[0].kind, Outcome::Receipt(Box::new(receipt)));
    assert_eq!(result(&retry), &Value::Bytes(committed.to_vec()));
    assert_eq!(ids(&rows(&mut owner, target, 9, None).await), [committed]);
    server.stop().await;
}

const INBOX: &str = r#"
import {pattern,handler,type PatternState,type Default,type Principal} from '@commonfabric/pattern-language';
type State = {owner:Principal; items:Default<{title:string}[],[]>};
const deliver = handler<{},State>((_,s)=>{s.items.push({title:"delivered"});});
const record = handler<{},State>((_,s,{issuer})=>{
  if (issuer !== s.owner) throw new Error("Owner required");
  s.items.push({title:"recorded"});
});
export const Inbox = pattern((s:PatternState<State>,{viewer})=>{
  const items = s.items.filter((_)=>viewer===s.owner);
  return {items:items.map((row)=>row.title),summary:items.length,deliver:deliver(s),record:record(s),
    verbRoles:{deliver:"sender",record:"writer"}};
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
        let (saved, o) = save(owner, target, INBOX, None, options(1, Condition::First)).await;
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
            instantiate(target, lock, [(input, principal(1))].into()),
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

fn assert_value(rows: &[u8], value: Value) {
    // Skip the single-field argument count and ID to match the typed value.
    let encoded = arguments(&[(1, value)].into()).unwrap();
    assert!(
        rows.windows(encoded.len() - 8).any(|v| v == &encoded[8..]),
        "{rows:?}"
    );
}

#[tokio::test]
async fn bound_owner_receives_offline_delivery_and_rebind_survives_restart() {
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
    commit(
        &mut owner,
        target,
        4,
        SpaceVerb::Grant(person(3), Role::Writer),
    )
    .await;
    drop(owner);
    let mut sender = server.connect(2).await;
    assert_eq!(
        result(&invoke(&mut sender, inbox.call(5, "deliver")).await),
        &Value::Unit
    );
    let mut owner = server.connect(1).await;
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
    let mut next = server.connect(3).await;
    inbox.assert_items(&mut next, None, &[]).await;
    subscribe(&mut owner, inbox.app, inbox.export("items")).await;
    let rebound = invoke(&mut owner, inbox.rebind(target, 7, principal(3))).await;
    assert_eq!(result(&rebound), &Value::Unit);
    assert_value(&rebound.deltas[0].delta, Value::Array(vec![]));
    inbox
        .assert_items(&mut next, None, &["delivered", "recorded"])
        .await;
    server.stop().await;
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    let mut next = server.connect(3).await;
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
    server.stop().await;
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
    let data = dir
        .path()
        .join("directory/data")
        .join(hex::encode(target.0));
    let cursor = data.join("cursor");
    let before = fs::read(&cursor).unwrap();
    let merged = invoke(&mut owner, merge.clone()).await;
    assert_merge(result(&merged), &[Some(ReasonClass::NotFound), None]);
    server.stop().await;

    // Keep the save batch and the preceding refusal. Withhold the save
    // finish, its verdict, the discard, and the directory publication.
    truncate_frames(&data.join("space.sqlite.space"), 3);
    let digest = content_hash(&[id(1), merge.outcome_target().unwrap(), [6; 32]].concat());
    fs::remove_file(data.join(format!("receipt-{}", hex::encode(digest)))).unwrap();
    fs::write(cursor, before).unwrap();
    let server = Server::start(dir.path(), 99).await;
    let mut owner = server.connect(1).await;
    assert_eq!(invoke(&mut owner, merge).await.replies, merged.replies);
    server.stop().await;
    let store = commonfabric_core_store::binding::Store::open(data.join("space.sqlite")).unwrap();
    let space = core::SpaceInstance::open(store, true).unwrap();
    assert_eq!(space.history(PrincipalId(id(1))).unwrap().len(), 4);
}

// Model a stop at a frame boundary without changing the SQLite batch.
fn truncate_frames(journal: &Path, count: usize) {
    let bytes = fs::read(journal).unwrap();
    let mut frames = vec![];
    let mut offset = 0;
    while offset < bytes.len() {
        frames.push(offset);
        let len = u32::from_le_bytes(bytes[offset..offset + 4].try_into().unwrap());
        offset += 8 + len as usize + 32;
    }
    assert_eq!(offset, bytes.len());
    fs::write(journal, &bytes[..frames[frames.len() - count]]).unwrap();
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
    let data = dir
        .path()
        .join("directory/data")
        .join(hex::encode(target.0));
    let actor = PrincipalId(id(1));
    let database = data.join("space.sqlite");
    let server = if interrupt_replay {
        server.stop().await;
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
        // Stop just after SQLite commits the removal. Omit its finish,
        // its replay verdict, and the next step's prepare.
        truncate_frames(&data.join("space.sqlite.space"), 3);
        Server::start(dir.path(), 99).await
    } else {
        server
    };
    let digest = content_hash(&[id(1), site, [10; 32]].concat());
    let record = data.join(format!("receipt-{}", hex::encode(digest)));
    let proof = record.with_extension("provenance");
    let start = now();
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
        Kind::ActsFor,
        Scope::ALL,
        start,
        Some(start + 55000),
    )
    .unwrap();
    let (mut device, control) = server.open(2, vec![link.encode().unwrap()]).await;
    assert!(matches!(control, Control::Welcome { .. }));
    // Fail the first rename between durable discard and receipt indexing.
    fs::create_dir(&proof).unwrap();
    let reply = exchange(
        &mut device,
        ClientMessage::Event(merge.clone()).encode().unwrap(),
    )
    .await;
    assert!(
        matches!(
            Control::decode(&reply),
            Some(Control::Closing {
                reason: commonfabric_core_abi::session::Closing::Restart,
                ..
            })
        ),
        "{:?}",
        FrameMessage::decode_batch(&reply)
    );
    server.stop().await;
    assert!(!record.exists());
    fs::remove_dir(&proof).unwrap();

    let ingresses = {
        let store = Store::open(&database).unwrap();
        let log = Branch::open(&store, actor, branch).unwrap();
        let ingresses = log.events().iter().map(|e| e.ingress).collect::<Vec<_>>();
        let mut reader = store.reader().unwrap();
        reader
            .read(|s| {
                let head = s.image_positions()?;
                assert_eq!(head.batch, 8);
                let batch = |n| read_batch(s, head.generation, n).unwrap().unwrap();
                let removal = batch(5);
                let [event] = removal.events.as_slice() else {
                    panic!()
                };
                assert_eq!(event.target, b"CF/admin/1");
                assert!(event.evidence.as_ref().unwrap().ends_with(&removed));
                assert!(event.outcome.applied());
                assert!(batch(6).is_source_install());
                for (n, name, applied) in [(7, "deliver", true), (8, "record", false)] {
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
    if interrupt_replay {
        // Keep the store commit and the journal through the last step's
        // prepare. Its verdict and the discard have not reached disk yet.
        truncate_frames(&data.join("space.sqlite.space"), 2);
    }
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
    if interrupt_replay {
        assert!(matches!(state, SettledState::NotRecorded { .. }));
    } else {
        let SettledState::Found(receipt) = state else {
            panic!()
        };
        assert!(proof.is_file());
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
    assert_eq!(space.history(actor).unwrap().len(), 9);
    assert_eq!(space.lineages(actor).unwrap()[0].revision, 2);
    assert!(space.branches(actor).unwrap().is_empty());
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
        result(&invoke(&mut reader, inbox.rebind(target, 7, principal(3))).await),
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
async fn shipped_home_releases_offline_offers_and_spaces_only_to_the_bound_owner() {
    use commonfabric_core_compiler::PlanLock;
    use commonfabric_core_store::binding::Store;

    let source = include_str!("../../../../patterns-row/system/home-protocols/main.tsx");
    let shipped = include_bytes!("../../../../patterns-row/system/home-protocols/root.lock");
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (saved, options) = save(
        &mut owner,
        target,
        source,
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
    let data = dir
        .path()
        .join("directory/data")
        .join(hex::encode(target.0));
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
            reason.map(|r| Value::Enum(r as u32))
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
        json!({"creators":{(did(&id(1))):3},"invitation_lifetime_ms":60000}).to_string(),
    )
    .unwrap();
    let command = || {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"));
        cmd.arg("--compile-mode")
            .arg("in-process")
            .arg(&file)
            .env_remove("CF_ROW_SIGNING_SEED_FILE");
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
    assert!(String::from_utf8_lossy(&out.stderr).contains("CF_ROW_SIGNING_SEED_FILE"));
    let mut child = Process(
        command()
            .env("CF_ROW_SIGNING_SEED_FILE", seed)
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
    assert_eq!(health, (200, br#"{"status":"ready"}"#.to_vec()));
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
    let target = (id(10), create(&mut owner, &genesis(10, 1, 7)).await);
    let invitation = [7; 16];
    let gift = SpaceVerb::Invite(core::Invite {
        id: invitation,
        role: Role::Reader,
        addressee: Some(PrincipalId(id(3))),
        max_uses: 1,
        expires_at_ms: now() as i64 + 50000,
        note: "Join",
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
    let start = now();
    let link = Delegation::issue(
        &key(1),
        key(2).did().clone(),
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
    new.genesis.signature = key(12)
        .try_sign(&new.genesis.signing_bytes())
        .unwrap()
        .to_vec();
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
