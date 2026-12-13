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
    http::{serve_directory, serve_multi},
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
    assert_eq!(result(&invoke(&mut owner, merge).await), &Value::Unit);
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
