//! Signed deployment sockets, crash recovery and live SPACE contracts.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/press.rs"]
mod press;

#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::{
    session::{ClientKind, Control, Open},
    source::{Diagnostic, SaveResult},
};
use commonfabric_core_exec::space_instance::{
    self as core, PrincipalId, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject,
    space_review_signing_bytes,
};
use commonfabric_core_identity::{DelegationId, MlDsa65Did, Target};
use commonfabric_core_ir::bundle::content_hash;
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
};
use futures_util::{SinkExt, StreamExt};
use socket::{LIMIT, Socket, key};
use std::{
    fs,
    net::SocketAddr,
    path::Path,
    sync::Arc,
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{net::TcpListener, sync::oneshot, task::JoinHandle, time::timeout};
use tokio_tungstenite::{
    connect_async,
    tungstenite::{Message, client::IntoClientRequest},
};

include!("support/directory.rs");

#[tokio::test]
async fn xspace_61_downgrade_ends_only_the_members_window() {
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    commit(
        &mut owner,
        target,
        1,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let mut viewer = server.connect(2).await;
    subscribe(&mut viewer, target, 1).await;
    subscribe(&mut viewer, target, 3).await;
    commit(
        &mut owner,
        target,
        2,
        SpaceVerb::Grant(person(2), Role::Sender),
    )
    .await;
    let (frame, ends) = FrameMessage::decode_batch(&receive(&mut viewer).await).unwrap();
    assert_eq!(ends.len(), 1);
    assert_eq!(ends[0].sub_id, 3);
    assert_eq!(ends[0].seq, frame.seq);
    assert_eq!(frame.deltas.len(), 1);
    assert_eq!(frame.deltas[0].sub_id, 1);
    commit(
        &mut owner,
        target,
        3,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    let (next, ends) = FrameMessage::decode_batch(&receive(&mut viewer).await).unwrap();
    assert!(ends.is_empty());
    assert_eq!(next.seq, frame.seq + 1);
    assert_eq!(next.deltas[0].sub_id, 1);
    drop((owner, viewer));
    server.stop().await;
}

include!("support/signed.rs");

#[tokio::test]
async fn t_conn_16_and_space_12_signed_grant_has_no_preflight_and_slots_are_isolated() {
    use commonfabric_core_protocol::{
        describe::{Describe, Described},
        session::Further,
    };
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (mut s, a) = signed_socket(&server).await;
    let challenge = exchange(&mut s, Further.encode()).await;
    let b = authenticate(&mut s, server.addr, &challenge, 1, 1, false, &[]).await;
    assert_ne!(a.session_anchor, b.session_anchor);
    assert_ne!(
        a.welcome.as_ref().unwrap().micro_mac_key,
        b.welcome.unwrap().micro_mac_key
    );
    let instance = create(&mut s, &genesis(10, 1, 7)).await;
    let describe = Describe {
        request_id: 2,
        instance,
        space: id(10),
    };
    let plan_hash = Described::decode(&exchange(&mut s, describe.encode().unwrap()).await)
        .unwrap()
        .plan_hash
        .0;
    let created_at_ms = now();
    let mut signed = wire::Signed {
        request_id: 3,
        session_slot: 0,
        space: key(10).public_key().to_vec(),
        body: wire::Body::Invoke(wire::Invocation {
            branch: None,
            client_event_id: vec![33; 32],
            event_seq: 1,
            created_at_ms,
            action: wire::Action::Event(Box::new(wire::Event {
                target: wire::Target {
                    instance,
                    handler: 1,
                    owning_row: None,
                },
                plan_hash,
                arguments: SpaceVerb::Grant(person(2), Role::Reader).arguments(),
                authority: wire::Authority::Space(Box::new(wire::SignedAct {
                    act: wire::Act {
                        space: id(10),
                        verb: 1,
                        terms: SpaceVerb::Grant(person(2), Role::Reader).arguments(),
                    },
                    surface: 2,
                    until_ms: created_at_ms + wire::ACT_LIFETIME_MS,
                })),
                session_scope_values: vec![],
                dependencies: vec![],
                after_burst_id: None,
                sealed_burst: None,
                statement: vec![],
            })),
        }),
        signature: vec![],
    };
    let payload = signed.payload(a.session_anchor, None, sha256).unwrap();
    assert!(payload.starts_with(b"cf-space-gesture-v3\0"));
    signed.signature = key(1).try_sign_cose(&payload).unwrap().to_vec();
    for _ in 0..2 {
        let bytes = exchange(&mut s, signed.encode().unwrap()).await;
        let (reply, _) = FrameMessage::decode_batch(&bytes).unwrap();
        assert!(
            matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
            "{reply:?}"
        );
    }
    let mut stale = signed.clone();
    let wire::Body::Invoke(call) = &mut stale.body else {
        unreachable!()
    };
    call.event_seq = 2;
    call.client_event_id = vec![51; 32];
    call.created_at_ms = now() - wire::ACT_LIFETIME_MS - 1;
    let wire::Action::Event(action) = &mut call.action else {
        unreachable!()
    };
    action.arguments = SpaceVerb::Grant(person(3), Role::Reader).arguments();
    let wire::Authority::Space(shown) = &mut action.authority else {
        unreachable!()
    };
    shown.until_ms = call.created_at_ms + wire::ACT_LIFETIME_MS;
    shown.act.terms = action.arguments.clone();
    stale.signature = key(1)
        .try_sign_cose(&stale.payload(a.session_anchor, None, sha256).unwrap())
        .unwrap()
        .to_vec();
    let reply = exchange(&mut s, stale.encode().unwrap()).await;
    assert_eq!(
        wire::Failure::decode(&reply).unwrap().reason,
        wire::Reason::StaleRender
    );
    // A device whose clock is ahead gets the lead that every event has (CALL-6).
    for (n, lead) in [(3, 50_000), (4, 300_000)] {
        let mut ahead = stale.clone();
        let wire::Body::Invoke(call) = &mut ahead.body else {
            unreachable!()
        };
        call.event_seq = n;
        call.client_event_id = vec![51 + n as u8; 32];
        call.created_at_ms = now() + lead;
        let wire::Action::Event(event) = &mut call.action else {
            unreachable!()
        };
        let wire::Authority::Space(shown) = &mut event.authority else {
            unreachable!()
        };
        shown.until_ms = call.created_at_ms + wire::ACT_LIFETIME_MS;
        ahead.signature = key(1)
            .try_sign_cose(&ahead.payload(a.session_anchor, None, sha256).unwrap())
            .unwrap()
            .to_vec();
        let reply = exchange(&mut s, ahead.encode().unwrap()).await;
        let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
        if n == 3 {
            assert_committed(&reply);
        } else {
            assert_expired(&reply);
        }
    }
    // A valid signature cannot attest to a delivery this session never saw.
    let mut unseen = stale.clone();
    let wire::Body::Invoke(call) = &mut unseen.body else {
        unreachable!()
    };
    call.created_at_ms = now();
    let wire::Action::Event(action) = &mut call.action else {
        unreachable!()
    };
    action.authority = wire::Authority::Reviewed(Box::new(
        commonfabric_core_kernel::trusted::interaction::Review {
            template_hash: [23; 32],
            action_node: 4,
            path: vec![1; 8],
            instance_handle: instance.to_vec(),
            row_handle: instance.to_vec(),
            rendered_positions: vec![0; 8],
            render_seq: 999,
            snapshot_digest: [1; 32],
            discloses_digest: [2; 32],
            inputs_digest: [3; 32],
            acts: vec![],
        },
    ));
    unseen.signature = key(1)
        .try_sign_cose(&unseen.payload(a.session_anchor, None, sha256).unwrap())
        .unwrap()
        .to_vec();
    let reply = exchange(&mut s, unseen.encode().unwrap()).await;
    assert_eq!(
        wire::Failure::decode(&reply).unwrap().reason,
        wire::Reason::StaleRender
    );
    let mut ordinary = signed.clone();
    let wire::Body::Invoke(i) = &mut ordinary.body else {
        unreachable!()
    };
    i.client_event_id = vec![34; 32];
    i.event_seq = 300;
    let wire::Action::Event(e) = &mut i.action else {
        unreachable!()
    };
    e.authority = wire::Authority::Ordinary;
    e.target.handler = SpaceVerbId::Unname as u32;
    e.arguments = commonfabric_core_abi::space::arguments(
        &[(
            1,
            commonfabric_core_protocol::outcome::Value::Bytes(b"unused".to_vec()),
        )]
        .into(),
    )
    .unwrap();
    let payload = ordinary.payload(a.session_anchor, None, sha256).unwrap();
    assert!(payload.starts_with(b"cf-event-v2\0"));
    ordinary.signature = key(1).try_sign_cose(&payload).unwrap().to_vec();
    let mut busy = ordinary.clone();
    let wire::Body::Invoke(call) = &mut busy.body else {
        unreachable!()
    };
    call.client_event_id = vec![97; 16];
    let wire::Action::Event(action) = &mut call.action else {
        unreachable!()
    };
    action.after_burst_id = Some([98; 16]);
    busy.signature = key(1)
        .try_sign_cose(&busy.payload(a.session_anchor, None, sha256).unwrap())
        .unwrap()
        .to_vec();
    let response = exchange(&mut s, busy.encode().unwrap()).await;
    assert!(matches!(
        FrameMessage::decode_batch(&response).unwrap().0.outcomes[0].kind,
        Outcome::Busy { .. }
    ));
    let bytes = exchange(&mut s, ordinary.encode().unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&bytes).unwrap();
    assert_eq!(reply.outcomes[0].client_event_id, vec![34; 32]);
    assert!(
        matches!(
            reply.outcomes[0].kind,
            Outcome::Committed { .. } | Outcome::Refused { .. }
        ),
        "{reply:?}"
    );
    // An older signed retry must still find the grant after an intervening call.
    let bytes = exchange(&mut s, signed.encode().unwrap()).await;
    assert!(matches!(
        FrameMessage::decode_batch(&bytes).unwrap().0.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    let mut setter = Setter::new(
        a.clone(),
        key(10).public_key(),
        wire::Target {
            instance,
            handler: 1,
            owning_row: None,
        },
        plan_hash,
    )
    .unwrap();
    let signer = key(1);
    setter.edit(&signer, 10, [10; 16], 2, 3, vec![1]).unwrap();
    let micro = setter.edit(&signer, 11, [11; 16], 2, 4, vec![2]).unwrap();
    let mut branched = micro[0].clone();
    *branched.last_mut().unwrap() = 1;
    add_branch(&mut branched);
    let response = exchange(&mut s, branched).await;
    assert_invalid(&response);
    let mut step = wire::Micro::decode(&micro[0]).unwrap();
    step.opening = None;
    step.burst_seq = 2;
    let mut continuation = step.encode().unwrap();
    *continuation.last_mut().unwrap() = 1;
    add_branch(&mut continuation);
    assert_invalid(&exchange(&mut s, continuation).await);
    let bytes = exchange(&mut s, micro[0].clone()).await;
    let (invalid, _) = FrameMessage::decode_batch(&bytes).unwrap();
    assert!(
        matches!(&invalid.replies[0].kind,Outcome::Rejected{reason} if reason.class()==ReasonClass::Invalid)
    );
    let seal = setter.seal(&signer, 15).unwrap();
    let mut branched = seal.clone();
    let n = branched.len();
    branched[n - 4] = 1;
    add_branch(&mut branched);
    assert_invalid(&exchange(&mut s, branched).await);
    let expired = wire::Failure::decode(&exchange(&mut s, seal).await).unwrap();
    assert_eq!(expired.reason, wire::Reason::ExpiredBurst([11; 16]));
    assert_eq!(expired.seq, invalid.seq + 2);
    signed.session_slot = 1;
    let closed = exchange(&mut s, signed.encode().unwrap()).await;
    assert_eq!(closed[5], 19);
    subscribe(&mut s, (id(10), instance), 1).await;
    let mut viewer = server.connect(2).await;
    subscribe(&mut viewer, (id(10), instance), 3).await;
    drop((s, viewer));
    server.stop().await;
}

use commonfabric_core_client::burst::Setter;
use commonfabric_core_server::lifecycle::{
    burst::{Bursts, Error},
    live_root::{Change, Projection, Window},
};
use tokio::time::Instant;

fn binding() -> wire::Session {
    wire::Session {
        session_slot: 7,
        session_anchor: [5; 32],
        welcome: Some(wire::Limits {
            micro_mac_key: [6; 32],
            seal_age_ms: 500,
            seal_deadline_ms: 1000,
            max_unsealed_frames: 2,
            max_unsealed_bytes: 4096,
            render_validity_ms: 60000,
        }),
    }
}

fn sender() -> Setter {
    Setter::new(
        binding(),
        key(10).public_key(),
        wire::Target {
            instance: [4; 32],
            handler: 2,
            owning_row: None,
        },
        [3; 32],
    )
    .unwrap()
}

fn projection(value: u8) -> Projection {
    Projection {
        rows: vec![value],
        spans: vec![],
    }
}

#[tokio::test]
async fn t_client_32_chain_is_authenticated_and_only_exact_projections_promote() {
    let mut client = sender();
    let signer = key(1);
    let context = binding();
    let mut server = Bursts::default();
    let start = Instant::now();
    let immediate = client.edit(&signer, 1, [1; 16], 0, 1, vec![1]).unwrap();
    let signed = wire::Signed::decode(&immediate[0]).unwrap();
    let payload = signed
        .payload(context.session_anchor, None, sha256)
        .unwrap();
    assert!(payload.starts_with(b"cf-event-v2\0"));
    commonfabric_core_identity::verify_indexed(
        signer.public_key(),
        7,
        signed.session_slot,
        &payload,
        &signed.signature,
    )
    .unwrap();
    client.settled([1; 16]);
    let first = client.edit(&signer, 2, [2; 16], 0, 2, vec![2]).unwrap();
    assert_eq!(
        server.micro(&context, &first[0], start, |_, _| Err(Error::Busy)),
        Err(Error::Busy)
    );
    assert!(
        server
            .micro(&context, &first[0], start, |_, _| Ok(()))
            .unwrap()
    );
    assert!(
        !server
            .micro(&context, &first[0], start, |_, _| panic!(
                "duplicate executed"
            ))
            .unwrap()
    );
    let second = client.edit(&signer, 3, [3; 16], 0, 3, vec![3]).unwrap();
    let positions = Positions {
        space: 1,
        user: None,
    };
    let mut window = Window::new(positions, projection(1));
    assert!(window.apply_provisional(None).is_none());
    server
        .micro(&context, &second[0], start, |_, step| {
            assert!(matches!(
                window.apply_provisional(Some(projection(step[0]))),
                Some(Change::Provisional(_))
            ));
            Ok(())
        })
        .unwrap();
    assert_eq!(window.first(true), (&projection(1), None));
    assert_eq!(window.first(false).1.unwrap().projection, projection(3));
    let seal = wire::Signed::decode(&second[1]).unwrap();
    let mut other = seal.clone();
    other.space = vec![22; 32];
    let target = wire::Target {
        instance: [4; 32],
        handler: 2,
        owning_row: None,
    };
    let wrong_space = other
        .payload(context.session_anchor, Some(&target), sha256)
        .unwrap();
    other.signature = signer.try_sign_cose(&wrong_space).unwrap().to_vec();
    assert_eq!(
        server.seal(
            &context,
            signer.public_key(),
            &other,
            start,
            |_, _| panic!()
        ),
        Err(Error::Invalid)
    );
    assert_eq!(
        server.seal(&context, key(2).public_key(), &seal, start, |_, _| panic!()),
        Err(Error::Invalid)
    );
    server
        .seal(&context, signer.public_key(), &seal, start, |o, steps| {
            assert_eq!(o.burst_id, [2; 16]);
            assert_eq!(steps, &[vec![2], vec![3]]);
            Ok(())
        })
        .unwrap();
    assert!(matches!(
        window.seal(
            Positions {
                space: 2,
                user: None
            },
            projection(3),
            None
        ),
        Change::Sealed {
            promoted_provisional_rev: 1,
            ..
        }
    ));
    let next = client.edit(&signer, 4, [4; 16], 1, 4, vec![4]).unwrap();
    let past = start - Duration::from_secs(2);
    server
        .micro(&context, &next[0], past, |o, _| {
            assert_eq!(o.after_burst_id, Some([2; 16]));
            window.apply_provisional(Some(projection(4)));
            Ok(())
        })
        .unwrap();
    assert_eq!(server.expired().await[0].burst_id, [4; 16]);
    assert!(matches!(window.revert(None), Some(Change::Reverted { .. })));
    assert_eq!(window.first(false), (&projection(3), None));
    assert_eq!(client.pending()[0].coalesced_argument, vec![3]);
    client.disconnect();
    let mut fresh = binding();
    fresh.session_anchor = [8; 32];
    fresh.session_slot = 6;
    for (seq, id) in [(1, [2; 16]), (2, [4; 16])] {
        let replay =
            wire::Signed::decode(&client.replay(&fresh, &signer, seq).unwrap().unwrap()).unwrap();
        let payload = replay.payload(fresh.session_anchor, None, sha256).unwrap();
        commonfabric_core_identity::verify_indexed(
            signer.public_key(),
            6,
            replay.session_slot,
            &payload,
            &replay.signature,
        )
        .unwrap();
        let wire::Body::Invoke(i) = replay.body else {
            panic!()
        };
        assert_eq!(i.client_event_id, id);
        let wire::Action::Event(e) = i.action else {
            panic!()
        };
        assert_eq!(e.after_burst_id, (seq == 2).then_some([2; 16]));
        assert!(e.dependencies.is_empty());
        client.settled(id);
    }
    assert!(client.replay(&fresh, &signer, 3).unwrap().is_none());
}

#[test]
fn t_store_31_anchors_survive_prefix_deletion_and_a_later_parent() {
    use commonfabric_core_kernel::text::{Coalescer, Side, layout};
    let mut a = Coalescer::default();
    let mut b = Coalescer::default();
    a.splice(0, 0..0, &[65, 66, 67], None).unwrap();
    let anchor = a.spans()[0]
        .deltas([1; 16])
        .next()
        .unwrap()
        .anchor(1, Side::After)
        .unwrap();
    a.splice(0, 0..1, &[], None).unwrap();
    b.splice(0, 0..0, &[88], Some(anchor)).unwrap();
    let (a, b) = (a.spans(), b.spans());
    for order in [
        [([1; 16], &a[0]), ([2; 16], &b[0])],
        [([2; 16], &b[0]), ([1; 16], &a[0])],
    ] {
        let text = layout(&order)
            .unwrap()
            .into_iter()
            .map(|u| u.value)
            .collect::<Vec<_>>();
        assert_eq!(String::from_utf16(&text).unwrap(), "BXC");
    }
}

#[test]
fn t_store_30_signer_interning_preserves_one_key_across_burst_signatures() {
    use commonfabric_core_store::{binding::Store, signers};
    let mut store = Store::open_in_memory().unwrap();
    let signer = key(1);
    let public = signer.public_key();
    let id = store.write(|w| signers::intern(w, public)).unwrap();
    assert_eq!(id, store.write(|w| signers::intern(w, public)).unwrap());
    let stored = store.read(|s| signers::by_id(s, id)).unwrap().unwrap();
    assert_eq!(&stored, public);
    assert!(
        store
            .read(|s| signers::by_key(s, key(2).public_key()))
            .unwrap()
            .is_none()
    );
    let mut client = sender();
    let mut server = Bursts::default();
    let t = Instant::now();
    client.edit(&signer, 1, [1; 16], 0, 1, vec![1]).unwrap();
    let first = client.edit(&signer, 2, [2; 16], 1, 2, vec![2]).unwrap();
    server
        .micro(&binding(), &first[0], t, |_, _| Ok(()))
        .unwrap();
    let seal = wire::Signed::decode(&client.seal(&signer, 3).unwrap()).unwrap();
    server
        .seal(&binding(), &stored, &seal, t, |_, _| Ok(()))
        .unwrap();
    assert_eq!(
        server.seal(&binding(), &stored, &seal, t, |_, _| panic!()),
        Err(Error::Expired)
    );
}

#[test]
fn t_client_32_conflicting_authenticated_step_drops_chain_and_a_rebase_cannot_promote() {
    let mut sender = sender();
    let mut server = Bursts::default();
    let signer = key(1);
    let t = Instant::now();
    sender.edit(&signer, 1, [1; 16], 0, 1, vec![1]).unwrap();
    let first = sender.edit(&signer, 2, [2; 16], 1, 2, vec![2]).unwrap();
    server
        .micro(&binding(), &first[0], t, |_, _| Ok(()))
        .unwrap();
    let mut other = wire::Micro::decode(&first[0]).unwrap();
    other.step_bytes.push(1);
    other
        .authenticate(&binding().welcome.unwrap().micro_mac_key)
        .unwrap();
    assert_eq!(
        server.micro(&binding(), &other.encode().unwrap(), t, |_, _| panic!()),
        Err(Error::Protocol)
    );
    assert!(server.drop_due(None).is_empty());
    let mut window = Window::new(
        Positions {
            space: 1,
            user: None,
        },
        projection(1),
    );
    window.apply_provisional(Some(projection(2)));
    let next = Positions {
        space: 2,
        user: None,
    };
    assert!(
        matches!(window.seal(next,projection(2),Some(projection(3))),Change::Confirmed{remaining:Some(ref overlay),..} if overlay.base_positions==next)
    );
    assert!(matches!(
        window.revert(None),
        Some(Change::Reverted {
            remaining: None,
            ..
        })
    ));
    assert_eq!(window.first(false), (&projection(2), None));
}

#[test]
fn immediate_edit_survives_disconnect_until_settlement() {
    let mut client = sender();
    let signer = key(1);
    client.set_generation(7);
    client.edit(&signer, 10, [1; 16], 1, 1, vec![7]).unwrap();
    client.disconnect();
    assert_eq!(client.pending().len(), 1);
    assert_eq!(client.pending()[0].sent_generation, Some(7));
    assert_eq!(client.pending()[0].coalesced_argument, vec![7]);
    assert!(client.replay(&binding(), &signer, 2).unwrap().is_some());
    client.settled([1; 16]);
    assert!(client.pending().is_empty());
}

#[test]
fn reverting_a_durable_lookalike_reveals_an_earlier_writer() {
    let mut w = Window::new(
        Positions {
            space: 1,
            user: None,
        },
        projection(1),
    );
    w.apply_provisional(Some(projection(2)));
    w.apply_provisional(Some(projection(1)));
    assert!(
        matches!(w.revert(Some(projection(2))),Some(Change::Reverted{remaining:Some(ref p),..}) if p.projection==projection(2))
    );
    assert_eq!(w.first(false).1.unwrap().projection, projection(2));
}

fn add_branch(frame: &mut Vec<u8>) {
    frame.extend([6, 8, 0, 0, 0]);
    frame.extend(3u64.to_le_bytes());
    let len = (frame.len() - 10) as u32;
    frame[6..10].copy_from_slice(&len.to_le_bytes());
}

fn assert_invalid(bytes: &[u8]) {
    let reply = FrameMessage::decode_batch(bytes).unwrap().0;
    assert!(
        matches!(&reply.replies[0].kind,Outcome::Rejected{reason} if reason.class()==ReasonClass::Invalid)
    );
}
const SOURCE: &str = r#"
import {pattern,handler,type PatternState,type Default} from '@commonfabric/pattern-language';
type Item = {title:string; priority:Default<number,1>};
type State = {items:Default<Item[],[]>};
const append = handler<{title:string},State>(({title},s)=>{s.items.push({title});});
export const List = pattern((s:PatternState<State>)=>({add:append(s),count:s.items.length}));
"#;

#[tokio::test]
async fn branch_continuation_without_an_opening_rejects_only_the_edit() {
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (mut socket, binding) = signed_socket(&server).await;
    let mut continuation = wire::Micro {
        session_slot: binding.session_slot,
        burst_slot: 17,
        burst_seq: 2,
        opening: None,
        step_bytes: vec![1],
        mac: [0; 16],
    }
    .encode()
    .unwrap();
    *continuation.last_mut().unwrap() = 1;
    add_branch(&mut continuation);
    assert_invalid(&exchange(&mut socket, continuation).await);
    create(&mut socket, &genesis(10, 1, 7)).await;
    drop(socket);
    server.stop().await;
}

/// Takes the notices of the build out of the answer to a save. A later answer
/// comes from the recorded installation and does not repeat them (PLAN-64).
fn take_notices(saved: &mut SaveResult) -> Vec<Diagnostic> {
    match saved {
        SaveResult::Accepted { diagnostics, .. } => std::mem::take(diagnostics),
        other => panic!("{other:?}"),
    }
}

fn signed_install(
    binding: &wire::Session,
    signer: u8,
    branch: Option<u64>,
) -> (Vec<u8>, wire::Signed) {
    use commonfabric_core_abi::source::{LockMode, SourceBundle, SourceMessage};
    let raw = SourceMessage::SavePattern {
        request_id: 7,
        space: id(10).to_vec(),
        bundle: SourceBundle {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), SOURCE.into())].into(),
            lock: None,
        },
        lock_mode: LockMode::Init,
        expected_plan_hash: None,
    }
    .encode()
    .unwrap();
    let mut signed = wire::Signed {
        request_id: 7,
        session_slot: 0,
        space: key(10).public_key().to_vec(),
        body: wire::Body::Invoke(wire::Invocation {
            branch,
            event_seq: 1,
            created_at_ms: now(),
            client_event_id: vec![7; 32],
            action: wire::Action::Save(wire::Save {
                bundle: raw[50..raw.len() - 6].to_vec(),
                compile_options: vec![1],
                expected_plan_hash: None,
                condition: vec![0],
            }),
        }),
        signature: vec![],
    };
    signed.signature = key(signer)
        .try_sign_cose(
            &signed
                .payload(binding.session_anchor, None, sha256)
                .unwrap(),
        )
        .unwrap()
        .to_vec();
    (raw, signed)
}

#[tokio::test]
async fn installing_saves_require_a_signed_invocation() {
    use commonfabric_core_abi::source::{SaveResult, SourceMessage};
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (mut s, binding) = signed_socket(&server).await;
    create(&mut s, &genesis(10, 1, 7)).await;
    let (raw, signed) = signed_install(&binding, 1, None);
    // Advance the window with a second installation before redelivering
    // the original request. Both the sequence and request ID are old.
    let mut newer = signed.clone();
    newer.request_id = 8;
    let wire::Body::Invoke(invocation) = &mut newer.body else {
        unreachable!()
    };
    invocation.event_seq = 300;
    invocation.client_event_id = vec![8; 32];
    newer.signature = key(1)
        .try_sign_cose(&newer.payload(binding.session_anchor, None, sha256).unwrap())
        .unwrap()
        .to_vec();
    for request in [&signed, &newer, &signed] {
        let bytes = exchange(&mut s, request.encode().unwrap()).await;
        assert!(
            matches!(
                SourceMessage::decode(&bytes),
                Some(SourceMessage::SavePatternResult {
                    request_id,
                    result: SaveResult::Accepted { .. },
                    ..
                }) if request_id == request.request_id
            ),
            "{:?}",
            SourceMessage::decode(&bytes)
        );
    }
    let path = commonfabric_core_server::directory::sharded_path(
        &temp.path().join("directory/data"),
        id(10),
    )
    .join("space.sqlite");
    let db =
        rusqlite::Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM signers WHERE public_key=?1",
            [key(1).public_key().as_slice()],
            |r| r.get::<_, u64>(0)
        )
        .unwrap(),
        1
    );
    assert_eq!(exchange(&mut s, raw).await[5], 19);
    drop(s);
    server.stop().await;
}

async fn instantiate(owner: &mut Socket, target: Space, lock: &[u8]) -> [u8; 32] {
    instantiate_with(owner, target, lock, &[]).await
}

/// Creates an instance and binds these inputs, by their names in the lock.
async fn instantiate_with(
    owner: &mut Socket,
    target: Space,
    lock: &[u8],
    inputs: &[(String, call::Value)],
) -> [u8; 32] {
    use call::Value;
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_compiler::PlanLock;

    let lock = PlanLock::parse(std::str::from_utf8(lock).unwrap()).unwrap();
    let inputs = inputs
        .iter()
        .map(|(name, value)| (lock.exports.active[name], value.clone()))
        .collect();
    let args = arguments(
        &[
            (1, Value::Bytes(hex::decode(&lock.lineage).unwrap())),
            (2, Value::Record(inputs)),
            (3, Value::Bool(false)),
        ]
        .into(),
    )
    .unwrap();
    let created = invoke(
        owner,
        event(target, 2, SpaceVerbId::Instantiate, args, None),
    )
    .await;
    let Outcome::Receipt(o) = &created.replies[0].kind else {
        panic!("{created:?}")
    };
    let Disposition::Committed {
        result: Shown::Value(Value::Bytes(id)),
        ..
    } = &o.disposition
    else {
        panic!("{o:?}")
    };

    id.as_slice().try_into().unwrap()
}

async fn fork_at(owner: &mut Socket, target: Space, batch: u64) -> u64 {
    use commonfabric_core_abi::space::arguments;
    let one = |value| arguments(&[(1, call::Value::Bytes(value))].into()).unwrap();
    let fork = invoke(
        owner,
        event(
            target,
            51,
            SpaceVerbId::Branch,
            one(batch.to_le_bytes().to_vec()),
            None,
        ),
    )
    .await;
    let Outcome::Receipt(receipt) = &fork.replies[0].kind else {
        panic!("{fork:?}")
    };
    let Disposition::Committed {
        result: Shown::Value(call::Value::Bytes(branch)),
        ..
    } = &receipt.disposition
    else {
        panic!("{receipt:?}")
    };
    u64::from_le_bytes(branch.as_slice().try_into().unwrap())
}

#[tokio::test]
async fn co_owner_recovers_and_retries_branch_changes_outside_the_sequence_window() {
    use commonfabric_core_abi::{
        describe::{Describe, Described},
        source::{SaveResult, SourceMessage},
        space::arguments,
    };
    use commonfabric_core_protocol::outcome_query::{
        OutcomeQuery, Settled, branch_target, installation_target,
    };

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (mut installer, session) = signed_socket(&server).await;
    let (_, save) = signed_install(&session, 1, None);
    let saved = exchange(&mut installer, save.encode().unwrap()).await;
    let Some(SourceMessage::SavePatternResult {
        result: SaveResult::Accepted { lock, .. },
        ..
    }) = SourceMessage::decode(&saved)
    else {
        panic!("Expected installation")
    };
    let instance = instantiate(&mut owner, target, &lock).await;
    let branch = fork_at(&mut owner, target, 2).await;
    commit(
        &mut owner,
        target,
        52,
        SpaceVerb::Grant(person(2), Role::Owner),
    )
    .await;
    let (mut socket, binding) = signed_socket_as(&server, 2).await;
    let (_, install) = signed_install(&binding, 2, Some(branch));
    let install = install.encode().unwrap();
    let accepted = exchange(&mut socket, install.clone()).await;
    let installation = |bytes: &[u8]| {
        let Some(SourceMessage::SavePatternResult {
            result, outcome, ..
        }) = SourceMessage::decode(bytes)
        else {
            panic!("Expected installation receipt")
        };
        assert!(matches!(result, SaveResult::Accepted { .. }));
        (result, outcome)
    };
    let mut original = installation(&accepted);
    assert!(!take_notices(&mut original.0).is_empty());
    let query = OutcomeQuery {
        request_id: 9,
        space_id: target.0,
        target: installation_target(Some(branch)),
        client_event_id: [7; 32],
    }
    .encode()
    .unwrap();
    let recovered = Settled::decode(&exchange(&mut socket, query.clone()).await).unwrap();
    let SettledState::Found(call::Outcome {
        disposition:
            Disposition::Committed {
                result: Shown::Value(call::Value::Bytes(bytes)),
                ..
            },
        ..
    }) = recovered.state
    else {
        panic!("{recovered:?}")
    };
    assert_eq!(installation(&bytes).0, original.0);
    // Even the branch creator cannot recover another actor's installation.
    let other = Settled::decode(&exchange(&mut owner, query.clone()).await).unwrap();
    assert!(matches!(other.state, SettledState::NotRecorded { .. }));

    let description = Describe {
        request_id: 1,
        space: target.0,
        instance: target.1,
    };
    let plan_hash = Described::decode(&exchange(&mut socket, description.encode().unwrap()).await)
        .unwrap()
        .plan_hash
        .0;
    let sign = |seq: u32, branch, handler: SpaceVerbId, arguments| {
        let mut signed = wire::Signed {
            request_id: seq,
            session_slot: 0,
            space: key(10).public_key().to_vec(),
            signature: vec![],
            body: wire::Body::Invoke(wire::Invocation {
                client_event_id: vec![seq as u8; 32],
                created_at_ms: now(),
                event_seq: seq.into(),
                branch,
                action: wire::Action::Event(Box::new(wire::Event {
                    target: wire::Target {
                        instance: target.1,
                        handler: handler as u32,
                        owning_row: None,
                    },
                    plan_hash,
                    arguments,
                    authority: wire::Authority::Ordinary,
                    dependencies: vec![],
                    session_scope_values: vec![],
                    after_burst_id: None,
                    sealed_burst: None,
                    statement: vec![],
                })),
            }),
        };
        signed.signature = key(2)
            .try_sign_cose(
                &signed
                    .payload(binding.session_anchor, None, sha256)
                    .unwrap(),
            )
            .unwrap()
            .to_vec();
        signed.encode().unwrap()
    };
    let one = |value| arguments(&[(1, call::Value::Bytes(value))].into()).unwrap();
    let remove = sign(2, Some(branch), SpaceVerbId::Remove, one(instance.to_vec()));
    let newer = sign(
        300,
        None,
        SpaceVerbId::Branch,
        one(2u64.to_le_bytes().to_vec()),
    );
    let first = exchange(&mut socket, remove.clone()).await;
    let first = FrameMessage::decode_batch(&first).unwrap().0;
    assert!(matches!(first.outcomes[0].kind, Outcome::Committed { .. }));
    let removal = OutcomeQuery {
        request_id: 10,
        space_id: target.0,
        target: branch_target(
            EventMessage::target_for(target.1, SpaceVerbId::Remove as u32, None),
            branch,
        ),
        client_event_id: [2; 32],
    }
    .encode()
    .unwrap();
    let recovered = Settled::decode(&exchange(&mut socket, removal.clone()).await).unwrap();
    let SettledState::Found(receipt) = recovered.state else {
        panic!("{recovered:?}")
    };
    assert_eq!(Outcome::Receipt(Box::new(receipt)), first.replies[0].kind);

    let advanced = exchange(&mut socket, newer).await;
    let advanced = FrameMessage::decode_batch(&advanced).unwrap().0;
    assert!(matches!(
        advanced.outcomes[0].kind,
        Outcome::Committed { .. }
    ));
    let replay = exchange(&mut socket, remove).await;
    assert_eq!(
        FrameMessage::decode_batch(&replay).unwrap().0.replies,
        first.replies
    );
    let replay = exchange(&mut socket, install).await;
    assert_eq!(installation(&replay), original);

    commit(
        &mut owner,
        target,
        53,
        SpaceVerb::Grant(person(2), Role::Reader),
    )
    .await;
    commit(
        &mut owner,
        target,
        54,
        SpaceVerb::Grant(person(3), Role::Reader),
    )
    .await;
    let mut other_reader = server.connect(3).await;
    let other = Settled::decode(&exchange(&mut other_reader, removal.clone()).await).unwrap();
    assert!(matches!(other.state, SettledState::NotRecorded { .. }));
    let mut reader = server.connect(2).await;
    for request in [query, removal] {
        let denied = Settled::decode(&exchange(&mut reader, request).await).unwrap();
        assert!(
            matches!(
                denied.state,
                SettledState::Found(call::Outcome {
                    disposition: Disposition::Undisclosed,
                    ..
                })
            ),
            "{denied:?}"
        );
    }
    drop((reader, other_reader, socket, installer, owner));
    server.stop().await;
}

struct LiveSetter {
    target: Space,
    instance: [u8; 32],
    hash: [u8; 32],
    handler: u32,
    view: u32,
    ui: u32,
}

const REVIEWED_SETTER: &str = r#"
import { pattern, handler, UI, type PatternState, type Default } from "@commonfabric/pattern-language";
type State = {title: Default<string, "Room">};
const save = handler<{value:string},State>(({value},s)=>{s.title=value;});
export default pattern((s: PatternState<State>)=>({save:save(s),title:s.title,[UI]:<div>{s.title}</div>}));
"#;

async fn install_live_setter(server: &Server) -> LiveSetter {
    let (mut owner, target) = setup(server).await;
    let (instance, handlers, view, ui, hash) =
        install_setters_with_ui(&mut owner, target, REVIEWED_SETTER).await;
    LiveSetter {
        target,
        instance,
        hash,
        handler: handlers["save"],
        view,
        ui: ui.expect("reviewed setter UI view"),
    }
}

async fn install_setter(owner: &mut Socket, target: Space) -> ([u8; 32], u32, u32, [u8; 32]) {
    let (instance, handlers, view, hash) = install_setters(owner, target, REVIEWED_SETTER).await;
    (instance, handlers["save"], view, hash)
}

async fn install_setters(
    owner: &mut Socket,
    target: Space,
    source: &str,
) -> (
    [u8; 32],
    std::collections::BTreeMap<String, u32>,
    u32,
    [u8; 32],
) {
    let (instance, handlers, view, _, hash) = install_setters_with_ui(owner, target, source).await;
    (instance, handlers, view, hash)
}

async fn install_setters_with_ui(
    owner: &mut Socket,
    target: Space,
    source: &str,
) -> (
    [u8; 32],
    std::collections::BTreeMap<String, u32>,
    u32,
    Option<u32>,
    [u8; 32],
) {
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    };
    use commonfabric_core_compiler::{CompileRequest, CompileResponse, compile_in_process};
    use commonfabric_core_ir::plan::decode_executable;
    let entry = "main.tsx".to_owned();
    let modules = std::collections::BTreeMap::from([(entry.clone(), source.to_owned())]);
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compile_in_process(&CompileRequest {
        entry: entry.clone(),
        modules: modules.clone(),
        lock: None,
        lock_mode: commonfabric_core_compiler::LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    })
    else {
        panic!("Expected an executable")
    };
    let hash = compiled.plan_hash;
    // Pin the lineage before installation so the saved plan has the configured hash.
    let bundle = SourceBundle {
        entry,
        modules,
        lock: Some(compiled.updated_lock.to_json().unwrap().into_bytes()),
    };
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let handlers = plan
        .interface
        .verbs
        .iter()
        .map(|(id, v)| {
            (
                String::from_utf16(&v.name.current.to_utf16()).unwrap(),
                id.0,
            )
        })
        .collect();
    let view = plan.interface.outputs.first_key_value().unwrap().0.0;
    let ui = compiled
        .updated_lock
        .views
        .active
        .get(&format!("{}.[UI]", compiled.root))
        .copied();
    let instance: [u8; 32] = {
        let save = SourceMessage::SavePattern {
            request_id: 4,
            space: target.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Check,
            bundle,
        };
        let options = Options {
            condition: Some(Condition::First),
            client_event_id: Some(vec![1; 32]),
            ..Default::default()
        };
        let reply = exchange(owner, save.encode_with(&options).unwrap()).await;
        let (response, _) = SourceMessage::decode_with(&reply).unwrap();
        let SourceMessage::SavePatternResult {
            result: SaveResult::Accepted {
                lock, plan_hash, ..
            },
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        assert_eq!(plan_hash, hash);
        instantiate(owner, target, &lock).await
    };

    (instance, handlers, view, ui, hash)
}

#[tokio::test]
async fn mixed_live_frame_keeps_the_binding_only_for_the_confirmed_export() {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_protocol::describe::row_binding;

    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let fixture = install_live_setter(&server).await;
    let space = fixture.target.0;
    let instance = fixture.instance;
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, _) = socket::subscription(
        browser,
        space.to_vec(),
        instance.to_vec(),
        false,
        fixture.ui,
    )
    .await;
    let export = |sub_id| {
        ClientMessage::Subscribe(SubscribeMessage {
            sub_id,
            request_id: 42 + sub_id,
            space: space.to_vec(),
            instance: instance.to_vec(),
            view: fixture.view,
            parameters: vec![],
            window: ViewWindow {
                cursor: vec![],
                count: 10,
            },
            held_plan_hashes: vec![],
            positions: None,
            include_changes: false,
            session_values: vec![],
        })
        .encode()
        .unwrap()
    };
    let first = exchange(&mut browser, export(2)).await;
    assert!(matches!(
        ServerMessage::decode(&first).unwrap(),
        ServerMessage::First(_)
    ));

    let mut setter = Setter::new(
        session,
        key(10).public_key(),
        wire::Target {
            instance,
            handler: fixture.handler,
            owning_row: None,
        },
        fixture.hash,
    )
    .unwrap();
    let signer = key(1);
    let args = |text: &str| arguments(&[(0, call::Value::text(&text.into()))].into()).unwrap();
    let t = now();
    setter
        .edit(&signer, t, [10; 16], 2, 1, args("Initial"))
        .unwrap();
    setter.settled([10; 16]);
    let micro = setter
        .edit(&signer, t + 1, [11; 16], 2, 2, args("Preview"))
        .unwrap();
    let preview = exchange(&mut browser, micro[0].clone()).await;
    let (_, pending) = FrameMessage::decode_live(&preview).unwrap();
    assert_eq!(pending[0].sub_id, 2);
    assert_eq!(pending[0].kind, LiveKind::Provisional);

    // A sibling that joined after the preview still needs the durable delta.
    let first = exchange(&mut browser, export(3)).await;
    let ServerMessage::First(first) = ServerMessage::decode(&first).unwrap() else {
        panic!("Expected the sibling's baseline")
    };
    let expected = row_binding(&first.dictionaries.identifiers, [3].into_iter(), 3)
        .unwrap()
        .unwrap();
    let sealed = exchange(&mut browser, setter.seal(&signer, now()).unwrap()).await;
    let (frame, marks) = FrameMessage::decode_live(&sealed).unwrap();
    assert_eq!(marks.len(), 1);
    assert_eq!(marks[0].sub_id, 2);
    assert_eq!(marks[0].kind, LiveKind::Sealed);
    let subs = frame.deltas.iter().map(|d| d.sub_id);
    assert_eq!(subs.clone().collect::<Vec<_>>(), [1, 3]);
    assert_eq!(
        row_binding(&frame.dictionaries.identifiers, subs, 3).unwrap(),
        Some(expected)
    );
    server.stop().await;
}

async fn pause_reads(
    path: std::path::PathBuf,
) -> (
    oneshot::Receiver<()>,
    std::sync::mpsc::Sender<()>,
    std::thread::JoinHandle<()>,
) {
    let (blocked, waiting) = oneshot::channel();
    let (paused, ready) = oneshot::channel();
    let (resume, wait) = std::sync::mpsc::channel();
    let maintenance = std::thread::spawn(move || {
        commonfabric_core_store::binding::pause_space_reads_for_test(
            &path,
            move || {
                let _ = blocked.send(());
            },
            || {
                paused.send(()).unwrap();
                wait.recv_timeout(LIMIT).unwrap();
            },
        )
        .unwrap()
    });
    timeout(LIMIT, ready).await.unwrap().unwrap();
    (waiting, resume, maintenance)
}

fn preview_setter(
    session: &wire::Session,
    instance: [u8; 32],
    handler: u32,
    hash: [u8; 32],
) -> Setter {
    Setter::new(
        session.clone(),
        key(10).public_key(),
        wire::Target {
            instance,
            handler,
            owning_row: None,
        },
        hash,
    )
    .unwrap()
}

async fn preview(
    browser: &mut Socket,
    setter: &mut Setter,
    t: u64,
    slot: u16,
    value: &str,
) -> LiveChange {
    use commonfabric_core_abi::space::arguments;
    let args = arguments(&[(0, call::Value::text(&value.into()))].into()).unwrap();
    let signer = key(1);
    // An unsent predecessor lets a seal wait for a snapshot without committing.
    setter
        .edit(&signer, t, [slot as u8 + 10; 16], slot, 1, args.clone())
        .unwrap();
    let micro = setter
        .edit(&signer, t + 1, [slot as u8; 16], slot, 2, args)
        .unwrap();
    let (_, mut changes) =
        FrameMessage::decode_live(&exchange(browser, micro[0].clone()).await).unwrap();
    assert_eq!(changes[0].kind, LiveKind::Provisional);
    changes.remove(0)
}

#[tokio::test]
async fn preview_reverts_for_another_viewer_when_the_writer_socket_drops() {
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (instance, handler, view, hash) = install_setter(&mut owner, target).await;
    let (writer, session) = signed_socket(&server).await;
    let (mut writer, _) =
        socket::subscription(writer, target.0.to_vec(), instance.to_vec(), false, view).await;
    let (viewer, _) = signed_socket(&server).await;
    let (mut viewer, _) =
        socket::subscription(viewer, target.0.to_vec(), instance.to_vec(), false, view).await;
    let mut setter = preview_setter(&session, instance, handler, hash);
    preview(&mut writer, &mut setter, now(), 1, "draft").await;
    let (_, first) = FrameMessage::decode_live(&receive(&mut viewer).await).unwrap();
    assert_eq!(first[0].kind, LiveKind::Provisional);
    drop(writer);
    let (frame, changes) = FrameMessage::decode_live(&receive(&mut viewer).await).unwrap();
    assert!(frame.deltas.is_empty());
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].kind, LiveKind::Reverted);
    assert_eq!(changes[0].positions, first[0].positions);
    assert!(changes[0].revision > first[0].revision);
    drop((owner, viewer));
    server.stop().await;
}

#[tokio::test]
async fn expiration_reveals_the_surviving_setter_during_maintenance() {
    check_surviving_setter(false).await;
}

#[tokio::test]
async fn expiration_keeps_the_survivor_after_an_unrelated_durable_edit() {
    check_surviving_setter(true).await;
}

async fn check_surviving_setter(durable_edit: bool) {
    use commonfabric_core_abi::space::arguments;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (instance, handlers, view, hash) = install_setters(
        &mut owner,
        target,
        r#"
import { pattern, handler, type PatternState, type Default } from "@commonfabric/pattern-language";
type State = {title: Default<string, "Room">, body: Default<string, "Empty">, items: Default<{text:string}[], []>};
const title = handler<{value:string},State>(({value},s)=>{s.title=value;});
const body = handler<{value:string},State>(({value},s)=>{s.body=value;});
export default pattern((s: PatternState<State>)=>({
  title:title(s), body:body(s), note:s.title + String(s.items.length)
}));
"#,
    )
    .await;
    let handler = handlers["title"];
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, _) =
        socket::subscription(browser, target.0.to_vec(), instance.to_vec(), false, view).await;
    let mut first = preview_setter(&session, instance, handler, hash);
    let mut second = preview_setter(&session, instance, handler, hash);
    let t = now();
    preview(&mut browser, &mut first, t, 1, "First").await;
    let survivor = preview(&mut browser, &mut second, t, 2, "Survivor").await;
    assert_eq!(survivor.positions.space, Positions::TOLD);
    // The earliest deadline belongs to the writer whose step is now visible.
    let args = arguments(&[(0, call::Value::text(&"Cover".into()))].into()).unwrap();
    let step = first.edit(&key(1), t + 2, [1; 16], 1, 3, args).unwrap();
    let (_, cover) =
        FrameMessage::decode_live(&exchange(&mut browser, step[0].clone()).await).unwrap();
    assert_ne!(cover[0].delta, survivor.delta);
    if durable_edit {
        let frame = invoke(
            &mut owner,
            EventMessage {
                space: target.0.to_vec(),
                instance: instance.to_vec(),
                handler: handlers["body"],
                client_event_id: vec![42; 32],
                plan: Some(hash),
                created_at_ms: now() as f64,
                arguments: arguments(&[(0, call::Value::text(&"Hidden".into()))].into()).unwrap(),
                evidence: None,
                session_values: vec![],
                owning_row: None,
                dependencies: vec![],
                statement: vec![],
            },
        )
        .await;
        assert!(matches!(frame.outcomes[0].kind, Outcome::Committed { .. }));
        // The edit can still be on its way to the browser. The server takes the
        // owner's next request once it has sent the edit to every page.
        let describe = commonfabric_core_protocol::describe::Describe {
            request_id: 43,
            instance,
            space: target.0,
        };
        let reply = exchange(&mut owner, describe.encode().unwrap()).await;
        assert!(commonfabric_core_protocol::describe::Described::decode(&reply).is_some());
    }
    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("directory/data"),
        target.0,
    )
    .join("space.sqlite");
    let (waiting, resume, maintenance) = pause_reads(path).await;
    browser
        .send(Message::Binary(second.seal(&key(1), now()).unwrap().into()))
        .await
        .unwrap();
    tokio::select! {
        biased;
        _ = receive(&mut browser) => panic!("Received a reply before the seal blocked"),
        signal = waiting => signal.unwrap(),
    }
    let packets = [receive(&mut browser).await, receive(&mut browser).await];
    assert!(packets.iter().any(|b| {
        wire::Failure::decode(b).is_ok_and(|f| f.reason == wire::Reason::ExpiredBurst([1; 16]))
    }));
    let revealed = packets
        .iter()
        .find_map(|b| FrameMessage::decode_live(b).ok())
        .expect("Missing preview after expiration")
        .1;
    assert_eq!(revealed[0].kind, LiveKind::Provisional);
    assert_eq!(revealed[0].sub_id, survivor.sub_id);
    assert!(revealed[0].revision > cover[0].revision);
    assert_eq!(revealed[0].delta, survivor.delta);
    resume.send(()).unwrap();
    maintenance.join().unwrap();
    let (reply, _) = FrameMessage::decode_batch(&receive(&mut browser).await).unwrap();
    assert!(matches!(reply.outcomes[0].kind, Outcome::Busy { .. }));
    drop((owner, browser));
    server.stop().await;
}

#[tokio::test]
async fn middle_burst_expires_while_the_first_seal_waits_for_maintenance() {
    use commonfabric_core_protocol::payload::{Edit, decode_projection};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (instance, handlers, view, hash) = install_setters(
        &mut owner,
        target,
        r#"
import { pattern, handler, type PatternState, type Default } from "@commonfabric/pattern-language";
type State = {title: Default<string, "Room">, body: Default<string, "Empty">};
const title = handler<{value:string},State>(({value},s)=>{s.title=value;});
const body = handler<{value:string},State>(({value},s)=>{s.body=value;});
export default pattern((s: PatternState<State>)=>({
  title:title(s), body:body(s), note:s.title + "/" + s.body
}));
"#,
    )
    .await;
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, _) =
        socket::subscription(browser, target.0.to_vec(), instance.to_vec(), false, view).await;
    let mut first = preview_setter(&session, instance, handlers["title"], hash);
    let mut second = preview_setter(&session, instance, handlers["title"], hash);
    let mut third = preview_setter(&session, instance, handlers["body"], hash);
    let t = now();
    preview(&mut browser, &mut first, t, 1, "A").await;
    preview(&mut browser, &mut second, t, 2, "B").await;
    let before = preview(&mut browser, &mut third, t, 3, "C").await;
    let assert_note = |change: &LiveChange, expected: &str| {
        assert_eq!(change.kind, LiveKind::Provisional);
        let projection = decode_projection(&change.delta, true).unwrap();
        let expected = call::Value::text(&expected.into());
        assert!(
            projection.values().flatten().any(|edit| {
                let Edit::Update { fields, .. } = edit else {
                    return false;
                };
                fields
                    .values()
                    .flatten()
                    .any(|field| field.value.as_ref() == Some(&expected))
            }),
            "{projection:?}"
        );
    };
    assert_note(&before, "B/C");
    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("directory/data"),
        target.0,
    )
    .join("space.sqlite");
    let (waiting, resume, maintenance) = pause_reads(path).await;
    browser
        .send(Message::Binary(first.seal(&key(1), now()).unwrap().into()))
        .await
        .unwrap();
    timeout(LIMIT, waiting).await.unwrap().unwrap();
    // Expiration notices can overtake a queued live frame on the same socket.
    let mut expired = false;
    let revealed = loop {
        let packet = receive(&mut browser).await;
        if let Ok(failure) = wire::Failure::decode(&packet) {
            expired |= failure.reason == wire::Reason::ExpiredBurst([2; 16]);
        } else {
            break FrameMessage::decode_live(&packet).unwrap().1;
        }
    };
    assert!(expired);
    assert_eq!(revealed[0].sub_id, before.sub_id);
    assert!(revealed[0].revision > before.revision);
    assert_note(&revealed[0], "A/C");
    resume.send(()).unwrap();
    maintenance.join().unwrap();
    drop((owner, browser));
    server.stop().await;
}

#[tokio::test]
async fn missing_branch_and_application_outcomes_leave_the_preview_deadline_live() {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_protocol::outcome_query::{
        OutcomeQuery, Settled, branch_target, installation_target,
    };
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (instance, handler, view, hash) = install_setter(&mut owner, target).await;
    let data = dir.path().join("directory/data");
    let path = commonfabric_core_server::directory::sharded_path(&data, target.0);
    let batch = installed::batch(&path.join("space.sqlite"));
    let branch = fork_at(&mut owner, target, batch).await;
    let draft = ClientMessage::Event(EventMessage {
        space: target.0.to_vec(),
        instance: instance.to_vec(),
        handler,
        client_event_id: vec![42; 32],
        plan: Some(hash),
        created_at_ms: now() as f64,
        arguments: arguments(&[(0, call::Value::text(&"Draft".into()))].into()).unwrap(),
        evidence: None,
        session_values: vec![],
        owning_row: None,
        dependencies: vec![],
        statement: vec![],
    });
    let reply = exchange(&mut owner, draft.encode_scoped(Some(branch)).unwrap()).await;
    let (original, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert!(
        matches!(original.outcomes[0].kind, Outcome::Committed { .. }),
        "{original:?}"
    );
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, _) =
        socket::subscription(browser, target.0.to_vec(), instance.to_vec(), false, view).await;
    let mut setter = preview_setter(&session, instance, handler, hash);
    let pending = preview(&mut browser, &mut setter, now(), 1, "Temporary").await;
    let query = |request_id, digest| {
        OutcomeQuery {
            request_id,
            space_id: target.0,
            target: digest,
            client_event_id: [42; 32],
        }
        .encode()
        .unwrap()
    };
    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("directory/data"),
        target.0,
    )
    .join("space.sqlite");
    let (waiting, resume, maintenance) = pause_reads(path).await;
    let missing = exchange(
        &mut browser,
        query(8, installation_target(Some(branch + 1))),
    )
    .await;
    assert!(matches!(
        Settled::decode(&missing).unwrap().state,
        SettledState::Found(call::Outcome {
            disposition: Disposition::Undisclosed,
            ..
        })
    ));
    let digest = branch_target(EventMessage::target_for(instance, handler, None), branch);
    browser
        .send(Message::Binary(query(9, digest).into()))
        .await
        .unwrap();
    timeout(LIMIT, waiting).await.unwrap().unwrap();
    let packets = [receive(&mut browser).await, receive(&mut browser).await];
    assert!(packets.iter().any(|b| {
        wire::Failure::decode(b).is_ok_and(|f| f.reason == wire::Reason::ExpiredBurst([1; 16]))
    }));
    assert!(
        packets.iter().any(
            |b| FrameMessage::decode_live(b).is_ok_and(|(_, changes)| changes
                .iter()
                .any(|c| c.kind == LiveKind::Reverted && c.sub_id == pending.sub_id))
        )
    );
    resume.send(()).unwrap();
    maintenance.join().unwrap();
    let settled = Settled::decode(&receive(&mut browser).await).unwrap();
    assert_eq!(settled.request_id, 9);
    let SettledState::Found(receipt) = settled.state else {
        panic!("{settled:?}")
    };
    assert_eq!(
        Outcome::Receipt(Box::new(receipt)),
        original.replies[0].kind
    );
    drop((owner, browser));
    server.stop().await;
}

#[tokio::test]
async fn branch_installation_outcome_keeps_the_preview_deadline_live() {
    use commonfabric_core_abi::source::SourceMessage;
    use commonfabric_core_protocol::outcome_query::{OutcomeQuery, Settled, installation_target};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (instance, handler, view, hash) = install_setter(&mut owner, target).await;
    let branch = fork_at(&mut owner, target, 2).await;
    let (mut browser, session) = signed_socket(&server).await;
    let (_, install) = signed_install(&session, 1, Some(branch));
    let saved = exchange(&mut browser, install.encode().unwrap()).await;
    let Some(SourceMessage::SavePatternResult {
        result: mut original,
        ..
    }) = SourceMessage::decode(&saved)
    else {
        panic!("Expected a branch installation")
    };
    assert!(!take_notices(&mut original).is_empty());
    let (mut browser, _) =
        socket::subscription(browser, target.0.to_vec(), instance.to_vec(), false, view).await;
    let mut setter = preview_setter(&session, instance, handler, hash);
    let pending = preview(&mut browser, &mut setter, now(), 1, "Temporary").await;
    let query = OutcomeQuery {
        request_id: 9,
        space_id: target.0,
        target: installation_target(Some(branch)),
        client_event_id: [7; 32],
    }
    .encode()
    .unwrap();
    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("directory/data"),
        target.0,
    )
    .join("space.sqlite");
    let (waiting, resume, maintenance) = pause_reads(path).await;
    browser.send(Message::Binary(query.into())).await.unwrap();
    tokio::select! {
        biased;
        _ = receive(&mut browser) => panic!("Received a reply before the branch read blocked"),
        signal = waiting => signal.unwrap(),
    }
    let packets = [receive(&mut browser).await, receive(&mut browser).await];
    assert!(packets.iter().any(|b| {
        wire::Failure::decode(b).is_ok_and(|f| f.reason == wire::Reason::ExpiredBurst([1; 16]))
    }));
    assert!(
        packets.iter().any(
            |b| FrameMessage::decode_live(b).is_ok_and(|(_, changes)| changes
                .iter()
                .any(|c| c.kind == LiveKind::Reverted && c.sub_id == pending.sub_id))
        )
    );
    resume.send(()).unwrap();
    maintenance.join().unwrap();
    let settled = Settled::decode(&receive(&mut browser).await).unwrap();
    assert_eq!(settled.request_id, 9);
    let SettledState::Found(call::Outcome {
        disposition:
            Disposition::Committed {
                result: Shown::Value(call::Value::Bytes(bytes)),
                ..
            },
        ..
    }) = settled.state
    else {
        panic!("{settled:?}")
    };
    let Some(SourceMessage::SavePatternResult { result, .. }) = SourceMessage::decode(&bytes)
    else {
        panic!("Expected a recovered installation")
    };
    assert_eq!(result, original);
    drop((owner, browser));
    server.stop().await;
}

#[tokio::test]
async fn blocked_seal_keeps_another_spaces_burst_deadline_live() {
    use commonfabric_core_abi::space::arguments;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, first) = setup(&server).await;
    let second = (id(11), create(&mut owner, &genesis(11, 1, 8)).await);
    let a = install_setter(&mut owner, first).await;
    let b = install_setter(&mut owner, second).await;
    let (mut browser, session) = signed_socket(&server).await;
    let signer = key(1);
    let mut previews = Vec::new();
    for (slot, space_key, (space, _), (instance, handler, view, hash)) in
        [(1u16, 10, first, a), (2, 11, second, b)]
    {
        let mut request = subscription(space, instance, view);
        let ClientMessage::Subscribe(mut sub) = ClientMessage::decode(&request).unwrap() else {
            unreachable!()
        };
        sub.sub_id = u32::from(slot);
        request = ClientMessage::Subscribe(sub).encode().unwrap();
        assert!(matches!(
            ServerMessage::decode(&exchange(&mut browser, request).await),
            Ok(ServerMessage::First(_))
        ));
        let mut setter = Setter::new(
            session.clone(),
            key(space_key).public_key(),
            wire::Target {
                instance,
                handler,
                owning_row: None,
            },
            hash,
        )
        .unwrap();
        let args = arguments(&[(0, call::Value::text(&"Preview".into()))].into()).unwrap();
        let t = now();
        // Keep the first edit unsent so the seal has a missing predecessor.
        setter
            .edit(&signer, t, [20; 16], slot, 1, args.clone())
            .unwrap();
        let micro = setter
            .edit(&signer, t + 1, [slot as u8; 16], slot, 2, args)
            .unwrap();
        let (_, changes) =
            FrameMessage::decode_live(&exchange(&mut browser, micro[0].clone()).await).unwrap();
        assert_eq!(changes[0].kind, LiveKind::Provisional);
        previews.push(setter);
    }
    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("directory/data"),
        first.0,
    )
    .join("space.sqlite");
    let (waiting, resume, maintenance) = pause_reads(path).await;
    browser
        .send(Message::Binary(
            previews[0].seal(&signer, now()).unwrap().into(),
        ))
        .await
        .unwrap();
    timeout(LIMIT, waiting).await.unwrap().unwrap();
    let packets = [receive(&mut browser).await, receive(&mut browser).await];
    assert!(packets.iter().any(|b| {
        wire::Failure::decode(b).is_ok_and(|f| f.reason == wire::Reason::ExpiredBurst([2; 16]))
    }));
    assert!(packets.iter().any(|b| {
        FrameMessage::decode_live(b).is_ok_and(|(_, changes)| {
            changes
                .iter()
                .any(|c| c.sub_id == 2 && c.kind == LiveKind::Reverted)
        })
    }));
    resume.send(()).unwrap();
    maintenance.join().unwrap();
    let (reply, _) = FrameMessage::decode_batch(&receive(&mut browser).await).unwrap();
    assert!(matches!(reply.outcomes[0].kind, Outcome::Busy { .. }));
    drop((owner, browser));
    server.stop().await;
}

#[tokio::test]
async fn live_setter_releases_a_checked_preview_then_promotes_on_seal() {
    use commonfabric_core_abi::space::arguments;
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let (mut owner, target) = setup(&server).await;
    let (instance, handler, view, hash) = install_setter(&mut owner, target).await;
    let (browser, session) = signed_socket(&server).await;
    let (mut browser, first) =
        socket::subscription(browser, target.0.to_vec(), instance.to_vec(), false, view).await;
    let (standard, _) = socket_features(&server, 1, false).await;
    let (mut standard, _) =
        socket::subscription(standard, target.0.to_vec(), instance.to_vec(), false, view).await;
    let (second, other_session) = signed_socket(&server).await;
    let (mut second, _) =
        socket::subscription(second, target.0.to_vec(), instance.to_vec(), false, view).await;
    let mut setter = Setter::new(
        session.clone(),
        key(10).public_key(),
        wire::Target {
            instance,
            handler,
            owning_row: None,
        },
        hash,
    )
    .unwrap();
    let signer = key(1);
    let args = |text: &str| arguments(&[(0, call::Value::text(&text.into()))].into()).unwrap();
    let t = now();
    let initial = setter
        .edit(&signer, t, [10; 16], 2, 1, args("Initial"))
        .unwrap();
    setter.settled([10; 16]);
    let micro = setter
        .edit(&signer, t + 1, [11; 16], 2, 2, args("Preview"))
        .unwrap();
    let preview = exchange(&mut browser, micro[0].clone()).await;
    let (frame, _) = FrameMessage::decode_batch(&preview).unwrap();
    assert!(frame.replies.is_empty(), "{frame:?}");
    assert!(frame.deltas.is_empty());
    let (_, pending) = FrameMessage::decode_live(&preview).unwrap();
    assert_eq!(pending[0].kind, LiveKind::Provisional);
    assert!(!pending[0].delta.is_empty());
    let (_, peer_pending) = FrameMessage::decode_live(&receive(&mut second).await).unwrap();
    assert_eq!(peer_pending[0].kind, LiveKind::Provisional);
    let path = commonfabric_core_server::directory::sharded_path(
        &dir.path().join("directory/data"),
        target.0,
    )
    .join("space.sqlite");
    let db =
        rusqlite::Connection::open_with_flags(&path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
            .unwrap();
    let recorded = |id: u8| {
        db.query_row(
            "SELECT count(*) FROM events WHERE retry_key=?1",
            [[id; 16]],
            |r| r.get::<_, u64>(0),
        )
        .unwrap()
    };
    assert_eq!(recorded(11), 0);
    let sealed = exchange(&mut browser, setter.seal(&signer, now()).unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&sealed).unwrap();
    assert!(
        matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
        "{reply:?}"
    );
    assert!(reply.deltas.is_empty(), "{reply:?}");
    assert!(reply.dictionaries.identifiers.is_empty());
    let (_, marks) = FrameMessage::decode_live(&sealed).unwrap();
    assert_eq!(marks[0].kind, LiveKind::Sealed);
    assert_eq!(marks[0].revision, pending[0].revision);
    assert!(reply.seq > first.seq);
    let (_, peer_marks) = FrameMessage::decode_live(&receive(&mut second).await).unwrap();
    assert_eq!(peer_marks[0].kind, LiveKind::Sealed);
    assert_eq!(recorded(11), 1);
    assert_eq!(
        db.query_row(
            "SELECT count(*) FROM signers WHERE public_key=?1",
            [signer.public_key().as_slice()],
            |r| r.get::<_, u64>(0)
        )
        .unwrap(),
        1
    );
    let ordinary = receive(&mut standard).await;
    assert_eq!(
        FrameMessage::decode_batch(&ordinary)
            .unwrap()
            .0
            .deltas
            .len(),
        1
    );
    assert!(FrameMessage::decode_live(&ordinary).unwrap().1.is_empty());
    setter.settled([11; 16]);
    let micro = setter
        .edit(&signer, t + 2, [12; 16], 3, 3, args("Temporary"))
        .unwrap();
    let (_, pending) =
        FrameMessage::decode_live(&exchange(&mut browser, micro[0].clone()).await).unwrap();
    assert_eq!(pending[0].kind, LiveKind::Provisional);
    let (_, pending) = FrameMessage::decode_live(&receive(&mut second).await).unwrap();
    assert_eq!(pending[0].kind, LiveKind::Provisional);
    // Hold a real signed invocation at snapshot admission on the same
    // session. Its missing predecessor will produce Busy after maintenance.
    let mut lookup = wire::Signed::decode(&initial[0]).unwrap();
    let wire::Body::Invoke(call) = &mut lookup.body else {
        unreachable!()
    };
    let wire::Action::Event(event) = &mut call.action else {
        unreachable!()
    };
    event.after_burst_id = Some([99; 16]);
    lookup.signature = signer
        .try_sign_cose(
            &lookup
                .payload(session.session_anchor, None, sha256)
                .unwrap(),
        )
        .unwrap()
        .to_vec();
    let (waiting, resume, maintenance) = pause_reads(path).await;
    browser
        .send(Message::Binary(lookup.encode().unwrap().into()))
        .await
        .unwrap();
    tokio::select! {
        biased;
        _ = receive(&mut browser) => panic!("Sender received a reply before the lookup blocked"),
        _ = receive(&mut second) => panic!("Preview reverted before the lookup blocked"),
        signal = waiting => signal.unwrap(),
    }
    let (_, rollback) = FrameMessage::decode_live(&receive(&mut second).await).unwrap();
    assert_eq!(rollback[0].kind, LiveKind::Reverted);
    let packets = [receive(&mut browser).await, receive(&mut browser).await];
    assert!(packets.iter().any(|b| {
        wire::Failure::decode(b).is_ok_and(|f| f.reason == wire::Reason::ExpiredBurst([12; 16]))
    }));
    assert!(packets.iter().any(|b| {
        FrameMessage::decode_live(b)
            .is_ok_and(|(_, changes)| changes.iter().any(|c| c.kind == LiveKind::Reverted))
    }));
    resume.send(()).unwrap();
    maintenance.join().unwrap();
    let (reply, _) = FrameMessage::decode_batch(&receive(&mut browser).await).unwrap();
    assert!(matches!(reply.outcomes[0].kind, Outcome::Busy { .. }));
    assert_eq!(recorded(12), 0);
    // The newer writer remains visible when the older burst commits.
    let mut other = Setter::new(
        other_session,
        key(10).public_key(),
        wire::Target {
            instance,
            handler,
            owning_row: None,
        },
        hash,
    )
    .unwrap();
    let t = now();
    other
        .edit(&signer, t, [15; 16], 5, 1, args("Initial"))
        .unwrap();
    other.settled([15; 16]);
    setter.disconnect();
    setter.settled([12; 16]);
    setter
        .edit(&signer, t, [16; 16], 6, 4, args("Initial"))
        .unwrap();
    setter.settled([16; 16]);
    let a = setter
        .edit(&signer, t + 1, [13; 16], 7, 5, args("Older"))
        .unwrap();
    let b = other
        .edit(&signer, t + 2, [14; 16], 8, 2, args("Newer"))
        .unwrap();
    let _ = exchange(&mut browser, a[0].clone()).await;
    let _ = receive(&mut second).await;
    let _ = exchange(&mut second, b[0].clone()).await;
    let latest = FrameMessage::decode_live(&receive(&mut browser).await)
        .unwrap()
        .1;
    assert_eq!(latest[0].kind, LiveKind::Provisional);
    let commit = exchange(&mut browser, setter.seal(&signer, now()).unwrap()).await;
    assert_eq!(
        FrameMessage::decode_batch(&commit).unwrap().0.deltas.len(),
        1
    );
    let rebased = FrameMessage::decode_live(&receive(&mut browser).await)
        .unwrap()
        .1;
    assert_eq!(rebased[0].kind, LiveKind::Provisional);
    assert!(rebased[0].revision > latest[0].revision);
    let _ = receive(&mut second).await;
    let _ = receive(&mut second).await;
    let final_frame = exchange(&mut second, other.seal(&signer, now()).unwrap()).await;
    let marks = FrameMessage::decode_live(&final_frame).unwrap().1;
    assert_eq!(marks[0].kind, LiveKind::Sealed);
    assert_eq!(marks[0].revision, rebased[0].revision);
    assert_eq!((recorded(13), recorded(14)), (1, 1));
    for _ in 0..2 {
        let frame = receive(&mut standard).await;
        assert_eq!(
            FrameMessage::decode_batch(&frame).unwrap().0.deltas.len(),
            1
        );
        assert!(FrameMessage::decode_live(&frame).unwrap().1.is_empty());
    }
    server.stop().await;
}

fn assert_committed(reply: &FrameMessage) {
    assert!(
        matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
        "{reply:?}"
    );
}

fn assert_expired(reply: &FrameMessage) {
    assert!(
        matches!(&reply.replies[0].kind, Outcome::Rejected { reason }
            if reason.class() == ReasonClass::Expired),
        "{reply:?}"
    );
}

/// The number of a delivery is valid on one connection. A page that sends an
/// event again on another one leaves the number out before it signs.
#[tokio::test]
async fn an_event_sent_again_without_its_delivery_number_gets_the_first_answer() {
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_kernel::Stated;
    use commonfabric_core_protocol::statement::{Provenance, Statement};
    let dir = tempfile::tempdir().unwrap();
    let server = Server::start(dir.path(), 99).await;
    let setter = install_live_setter(&server).await;
    let (text, created) = (call::Value::text(&"Kitchen".into()), now());
    let sign = |session: &wire::Session, delivery, malformed: bool| {
        let typed = Stated {
            typed: true,
            ..Default::default()
        };
        let statement = Statement {
            delivery,
            control: None,
            provenance: Provenance {
                arguments: vec![(0, typed)],
                ..Default::default()
            },
        };
        let mut signed = wire::Signed {
            request_id: 1,
            session_slot: 0,
            space: key(10).public_key().to_vec(),
            signature: vec![],
            body: wire::Body::Invoke(wire::Invocation {
                client_event_id: vec![21; 32],
                event_seq: 1,
                created_at_ms: created,
                branch: None,
                action: wire::Action::Event(Box::new(wire::Event {
                    target: wire::Target {
                        instance: setter.instance,
                        handler: setter.handler,
                        owning_row: None,
                    },
                    plan_hash: setter.hash,
                    arguments: arguments(&[(0, text.clone())].into()).unwrap(),
                    authority: wire::Authority::Ordinary,
                    dependencies: vec![],
                    session_scope_values: vec![],
                    sealed_burst: None,
                    after_burst_id: None,
                    statement: if malformed {
                        vec![1]
                    } else {
                        statement.encode().unwrap()
                    },
                })),
            }),
        };
        let payload = signed.payload(session.session_anchor, None, sha256);
        signed.signature = key(1).try_sign_cose(&payload.unwrap()).unwrap().to_vec();
        signed.encode().unwrap()
    };
    let mut answers = Vec::new();
    for delivery in [Some(7), None] {
        let (mut socket, session) = signed_socket(&server).await;
        let reply = exchange(&mut socket, sign(&session, delivery, false)).await;
        let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert_committed(&reply);
        answers.push(reply.outcomes);
    }
    assert_eq!(answers[0], answers[1]);
    let (mut socket, session) = signed_socket(&server).await;
    let reply = exchange(&mut socket, sign(&session, None, true)).await;
    let (reply, _) = FrameMessage::decode_batch(&reply).unwrap();
    assert!(
        matches!(&reply.replies[0].kind, Outcome::Rejected { reason }
            if reason.class() == ReasonClass::Invalid),
        "{reply:?}"
    );
    server.stop().await;
}

fn assert_refused(reply: &FrameMessage, class: ReasonClass) {
    let reason = match &reply.replies[0].kind {
        Outcome::Receipt(outcome) => match &outcome.disposition {
            Disposition::Refused { reason } => reason,
            _ => panic!("{reply:?}"),
        },
        Outcome::Refused { reason } | Outcome::Rejected { reason } => reason,
        _ => panic!("{reply:?}"),
    };
    assert_eq!(reason.class(), class, "{reply:?}");
}

#[tokio::test]
async fn signed_template_uses_the_confirmed_delivery_without_a_nonce_request() {
    // The delivery that the press names proves when the page was drawn. A clock
    // on the device that is slow or fast by minutes proves nothing about it.
    for clock_ms in [0, -300_000, 50_000] {
        let reply = press_template(Press {
            clock_ms,
            ..Default::default()
        });
        assert_committed(&reply.await.unwrap());
    }
    // A press gets no more lead than any other event (CALL-6).
    let reply = press_template(Press {
        clock_ms: 300_000,
        ..Default::default()
    });
    assert_expired(&reply.await.unwrap());
}

#[tokio::test]
async fn t_client_24_a_press_commits_on_a_page_that_stood_longer_than_the_validity() {
    let reply = press_template(Press {
        validity_ms: 1,
        ..Default::default()
    });
    assert_committed(&reply.await.unwrap());
}

#[tokio::test]
async fn t_client_24_a_press_is_judged_by_what_is_true_when_it_commits() {
    let after = |meanwhile| {
        press_template(Press {
            meanwhile,
            ..Default::default()
        })
    };
    let changed = after(&[Meanwhile::Title("Hall")]).await;
    assert_refused(&changed.unwrap(), ReasonClass::Evidence);
    // The button showed what is true again.
    let returned = after(&[Meanwhile::Title("Hall"), Meanwhile::Title("Room")]).await;
    assert_committed(&returned.unwrap());
    let reader = after(&[Meanwhile::Role(Role::Reader)]).await;
    assert_refused(&reader.unwrap(), ReasonClass::Role(Role::Writer));
}

#[tokio::test]
async fn t_client_24_a_press_cannot_name_a_delivery_replaced_before_the_validity() {
    let reply = press_template(Press {
        validity_ms: 1,
        meanwhile: &[Meanwhile::Title("Hall"), Meanwhile::Title("Room")],
        ..Default::default()
    });
    assert_eq!(reply.await.unwrap_err(), wire::Reason::StaleRender);
}

/// The page of a person whom a handler takes off the list of a role shows the
/// same as before, and the server sends it a new view. The person can press on
/// neither view, and can press again after a handler has put them back.
#[tokio::test]
async fn t_client_24_a_press_is_refused_after_a_handler_took_the_role_away() {
    let press = |validity_ms, meanwhile, newest| {
        press_template(Press {
            source: FOR_A_ROLE,
            validity_ms,
            meanwhile,
            newest,
            ..Default::default()
        })
    };
    let late = press(1, &[Meanwhile::Alone], false).await;
    assert_eq!(late.unwrap_err(), wire::Reason::StaleRender);

    for (validity_ms, newest) in [(60_000, false), (60_000, true), (1, true)] {
        assert_committed(&press(validity_ms, &[], newest).await.unwrap());

        // The answer does not tell a person who may not read the value why.
        let removed = press(validity_ms, &[Meanwhile::Alone], newest).await;
        let removed = removed.unwrap();
        let Outcome::Receipt(receipt) = &removed.replies[0].kind else {
            panic!("{removed:?}")
        };
        let undisclosed = matches!(receipt.disposition, Disposition::Undisclosed);
        assert!(undisclosed, "{validity_ms} {newest}: {removed:?}");
    }

    let returned = press(1, &[Meanwhile::Alone, Meanwhile::Together], true).await;
    assert_committed(&returned.unwrap());
}

/// A refused press is recorded with the state that its delivery showed.
#[tokio::test]
async fn t_client_24_an_old_delivery_is_not_rebuilt_for_the_record_of_a_refusal() {
    for (validity_ms, rebuilt) in [(60_000, true), (1, false)] {
        let dir = tempfile::tempdir().unwrap();
        let reply = press_template_in(
            dir.path(),
            Press {
                validity_ms,
                sends: "changed",
                ..Default::default()
            },
        );
        assert_refused(&reply.await.unwrap(), ReasonClass::Evidence);
        let state = recorded_state(dir.path());
        assert_eq!(!state.is_empty(), rebuilt, "{validity_ms}");
        assert_eq!(state.windows(4).any(|part| part == b"Room"), rebuilt);
    }
}

/// The state that the record of the press holds.
fn recorded_state(dir: &Path) -> Vec<u8> {
    use commonfabric_core_store::{binding::Store, log::read_batch};
    let data = dir.join("spaces/data");
    let file =
        commonfabric_core_server::directory::sharded_path(&data, id(10)).join("space.sqlite");
    // The press is the only event of this person.
    let batch: u64 = rusqlite::Connection::open(&file)
        .unwrap()
        .query_row(
            "SELECT batch FROM events WHERE principal=?",
            [id(2)],
            |row| row.get(0),
        )
        .unwrap();
    let store = Store::open(&file).unwrap();
    let record = store
        .read(|s| read_batch(s, s.image_positions()?.generation, batch))
        .unwrap()
        .unwrap();
    store.park().unwrap();
    let evidence = record.events[0].evidence.as_ref().unwrap();
    let evidence = evidence.strip_prefix(b"CFRE\x01").unwrap();
    let signed = u32::from_le_bytes(evidence[..4].try_into().unwrap()) as usize;
    evidence[4 + signed..].to_vec()
}

/// What another person does between the delivery and the press.
enum Meanwhile {
    /// Gives the disclosed title another text.
    Title(&'static str),

    /// Gives the person who presses another role in the space.
    Role(Role),

    /// Takes everybody but the owner off the list of `FOR_A_ROLE`.
    Alone,

    /// Puts everybody back on the list of `FOR_A_ROLE`.
    Together,
}

/// A page with one reviewed control.
const REVIEWED: &str = r#"
import { pattern, handler, UI, type PatternState, type Default, type TrustedActionWrite } from "@commonfabric/pattern-language";
type State = {
  title: Default<string, "Room">;
  saved: TrustedActionWrite<Default<string, "">, typeof save,"Save","Room">;
};
const save = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.saved = detail.value;
});
const rename = handler<{ title: string }, State>(({ title }, s) => {
  s.title = title;
});
export default pattern((s: PatternState<State>) => ({
  save: save(s), rename: rename(s), saved: s.saved,
  [UI]: <div>{s.title}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" discloses={[s.title]} oncf-submit={save(s)} />{s.saved}</div>
}));
"#;

/// The same page, but only the bakers may send its event and read what it saves.
/// A handler can change who they are, and the page shows neither.
const FOR_A_ROLE: &str = r#"
import { pattern, handler, UI, type Confidential, type PatternState, type Default, type Principal, type TrustedActionWrite, type UserRole } from "@commonfabric/pattern-language";
type Bakers = readonly [UserRole<"bakers">];
type State = {
  bakers: Principal[];
  everybody: Principal[];
  title: Default<string, "Room">;
  saved: Confidential<TrustedActionWrite<Default<string, "">, typeof save,"Save","Room">, Bakers>;
};
const save = handler<{ detail: Confidential<{ value: string }, Bakers> }, State>(({ detail }, s) => {
  s.saved = detail.value;
});
const rename = handler<{ title: string }, State>(({ title }, s) => {
  s.title = title;
});
const alone = handler<void, State>((_, s, { issuer }) => {
  s.bakers = [issuer];
});
const together = handler<void, State>((_, s) => {
  s.bakers = s.everybody;
});
export default pattern((s: PatternState<State>) => ({
  save: save(s), rename: rename(s), alone: alone(s), together: together(s), saved: s.saved,
  [UI]: <div>{s.title}<cf-input data-ui-pattern="Room" data-ui-event-integrity="Room" data-ui-action="Save" discloses={[s.title]} oncf-submit={save(s)} /></div>
}));
"#;

/// How a person presses a reviewed control.
struct Press {
    /// The page with the control.
    source: &'static str,

    /// How far the clock of the device is ahead of the server's.
    clock_ms: i64,

    /// How long a press can name a replaced delivery.
    validity_ms: u64,

    /// The text that the event sends. The person entered "committed".
    sends: &'static str,

    /// What happens before the press. The page still shows what it showed.
    meanwhile: &'static [Meanwhile],

    /// Whether the press names the newest delivery and not the first one.
    newest: bool,
}

impl Default for Press {
    fn default() -> Self {
        Self {
            source: REVIEWED,
            clock_ms: 0,
            validity_ms: 60_000,
            sends: "committed",
            meanwhile: &[],
            newest: false,
        }
    }
}

/// Presses a reviewed control once, as a member who is not the owner, and
/// returns the server's answer.
async fn press_template(press: Press) -> Result<FrameMessage, wire::Reason> {
    let dir = tempfile::tempdir().unwrap();
    press_template_in(dir.path(), press).await
}

/// Deploys a page with known initial bindings and a pinned lineage.
async fn install_page(
    dir: &Path,
    source: &str,
    validity_ms: u64,
) -> (
    Server,
    Socket,
    Space,
    [u8; 32],
    Box<commonfabric_core_compiler::CompiledPlan>,
) {
    use call::Value;
    use commonfabric_core_abi::{
        administration::{Condition, Options},
        source::{LockMode, SaveResult, SourceBundle, SourceMessage},
    };
    use commonfabric_core_compiler::{CompileRequest, CompileResponse, compile_in_process};
    use serde_json::json;

    let entry = "main.tsx".to_owned();
    let modules = std::collections::BTreeMap::from([(entry.clone(), source.to_owned())]);
    let response = compile_in_process(&CompileRequest {
        entry: entry.clone(),
        modules: modules.clone(),
        lock: None,
        lock_mode: commonfabric_core_compiler::LockMode::Init,
        edits: Default::default(),
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let hash = compiled.plan_hash;
    // Pin the lineage before startup so the saved plan has the configured hash.
    let bundle = SourceBundle {
        entry,
        modules,
        lock: Some(compiled.updated_lock.to_json().unwrap().into_bytes()),
    };
    let settings = json!({"creators":{did(&id(1)):2}});
    fs::write(dir.join("creation.json"), settings.to_string()).unwrap();
    let config = SessionConfig {
        render_validity_ms: validity_ms,
        ..Default::default()
    };
    let server = Server::start_with(dir, 99, config).await;
    let (mut owner, target) = setup(&server).await;
    let instance: [u8; 32] = {
        let save = SourceMessage::SavePattern {
            request_id: 4,
            space: target.0.to_vec(),
            expected_plan_hash: None,
            lock_mode: LockMode::Check,
            bundle,
        };
        let options = Options {
            condition: Some(Condition::First),
            client_event_id: Some(vec![1; 32]),
            ..Default::default()
        };
        let reply = exchange(&mut owner, save.encode_with(&options).unwrap()).await;
        let (response, _) = SourceMessage::decode_with(&reply).unwrap();
        let SourceMessage::SavePatternResult {
            result: SaveResult::Accepted {
                lock, plan_hash, ..
            },
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        assert_eq!(plan_hash, hash);
        let both = [1, 2].map(|n| Some(Value::text(&did(&id(n)).as_str().into())));
        let list = |name: &str| {
            let input = format!("input:{}.{name}", compiled.root);
            (input, Value::Array(both.clone().into()))
        };
        let inputs = match source {
            FOR_A_ROLE => vec![list("bakers"), list("everybody")],
            MEMBERSHIP => vec![(
                format!("input:{}.ben", compiled.root),
                Value::text(&did(&id(4)).as_str().into()),
            )],
            _ => vec![],
        };
        instantiate_with(&mut owner, target, &lock, &inputs).await
    };
    (server, owner, target, instance, compiled)
}

/// Presses as `press_template` does, with the server's files in `dir`.
async fn press_template_in(dir: &Path, press: Press) -> Result<FrameMessage, wire::Reason> {
    use call::Value;
    use commonfabric_core_abi::space::arguments;
    use commonfabric_core_ir::plan::decode_executable;
    let (server, mut owner, target, instance, compiled) =
        install_page(dir, press.source, press.validity_ms).await;
    let hash = compiled.plan_hash;
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let verb =
        |name| compiled.updated_lock.exports.active[&format!("verb:{}.{name}", compiled.root)];
    let template = plan.templates.values().next().unwrap();

    let send = |n: u8, name, values: &[(u32, Value)]| EventMessage {
        handler: verb(name),
        instance: instance.to_vec(),
        ..event(
            target,
            n,
            SpaceVerbId::Grant,
            arguments(&values.iter().cloned().collect()).unwrap(),
            None,
        )
    };
    let rename = |n: u8, title: &str| send(n, "rename", &[(0, Value::text(&title.into()))]);
    assert_committed(&invoke(&mut owner, rename(40, "Room")).await);
    let writer = SpaceVerb::Grant(person(2), Role::Writer);
    commit(&mut owner, target, 41, writer).await;
    let (browser, session) = signed_socket_as(&server, 2).await;
    let (browser, first) = socket::subscription(
        browser,
        target.0.to_vec(),
        instance.to_vec(),
        true,
        template.view.0,
    )
    .await;
    let mut page = press::SignedPage {
        socket: browser,
        session,
        first,
        signer: 2,
        space: 10,
        clock_ms: press.clock_ms,
    };
    // An unrelated membership change advances the space without changing the title.
    let reader = SpaceVerb::Grant(person(3), Role::Reader);
    commit(&mut owner, target, 45, reader).await;
    for (n, change) in (46..).zip(press.meanwhile) {
        match change {
            Meanwhile::Title(title) => {
                assert_committed(&invoke(&mut owner, rename(n, title)).await);
                // The new view replaces the one that the press names.
                let text: Vec<u8> = title.encode_utf16().flat_map(u16::to_le_bytes).collect();
                while !receive(&mut page.socket)
                    .await
                    .windows(text.len())
                    .any(|part| part == text)
                {}
            }
            Meanwhile::Role(role) => {
                commit(&mut owner, target, n, SpaceVerb::Grant(person(2), *role)).await;
            }
            Meanwhile::Alone | Meanwhile::Together => {
                let verb = match change {
                    Meanwhile::Alone => "alone",
                    _ => "together",
                };
                let reply = invoke(&mut owner, send(n, verb, &[])).await;
                let Outcome::Receipt(receipt) = &reply.replies[0].kind else {
                    panic!("{reply:?}")
                };
                let Disposition::Committed { .. } = &receipt.disposition else {
                    panic!("{reply:?}")
                };
                let shown = loop {
                    let (frame, _) =
                        FrameMessage::decode_batch(&receive(&mut page.socket).await).unwrap();
                    let mut deltas = frame.deltas.iter();
                    if let Some(delta) = deltas.find(|delta| {
                        delta.sub_id == page.first.sub_id && delta.request_id.is_none()
                    }) {
                        break (frame.seq, delta.positions);
                    }
                };
                if press.newest {
                    (page.first.seq, page.first.positions) = shown;
                }
            }
        }
    }
    let changed = now();
    // With a validity of a minute the press comes at once.
    while press.validity_ms < 1000 && now() <= changed + press.validity_ms {
        tokio::task::yield_now().await;
    }
    let signed = page.sign(press::Press {
        plan: &plan,
        hash,
        template,
        node: 0,
        shown: &["Room"],
        typed: Some("committed"),
        sends: Some(press.sends),
        sequence: 1,
    });
    let mut reply = exchange(&mut page.socket, signed.encode().unwrap()).await;
    let answer = loop {
        if let Ok(failure) = wire::Failure::decode(&reply) {
            break Err(failure.reason);
        }
        // The changes before the press reach the page before its answer.
        match FrameMessage::decode_batch(&reply).unwrap() {
            (frame, _) if !frame.replies.is_empty() => break Ok(frame),
            _ => reply = receive(&mut page.socket).await,
        }
    };
    // Whatever the answer says, the owner reads what was written.
    let view = compiled.updated_lock.views.active[&format!("{}.saved", compiled.root)];
    let (_, shown) =
        socket::subscription(owner, target.0.to_vec(), instance.to_vec(), false, view).await;
    let written: Vec<u8> = "committed"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    let written = shown
        .rows
        .windows(written.len())
        .any(|part| part == written);
    let committed = answer.as_ref().is_ok_and(|frame| {
        let first = frame.outcomes.first();
        first.is_some_and(|outcome| matches!(outcome.kind, Outcome::Committed { .. }))
    });
    assert_eq!(written, committed, "{answer:?}");
    server.stop().await;
    answer
}

#[tokio::test]
async fn damaged_space_defers_a_signed_event_without_interrupting_the_same_session() {
    use commonfabric_core_abi::{
        describe::{Describe, Described},
        source::{SaveResult, SourceMessage},
    };
    use commonfabric_core_protocol::outcome_query::{OutcomeQuery, installation_target};
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (mut socket, _) = signed_socket(&server).await;
    let instance = create(&mut socket, &genesis(10, 1, 7)).await;
    let good = create(&mut socket, &genesis(11, 1, 8)).await;
    let describe = |space, instance, request_id| {
        Describe {
            request_id,
            instance,
            space: id(space),
        }
        .encode()
        .unwrap()
    };
    let plan_hash = Described::decode(&exchange(&mut socket, describe(10, instance, 2)).await)
        .unwrap()
        .plan_hash
        .0;
    drop(socket);
    server.stop().await;

    let root = temp.path().join("directory");
    let path = commonfabric_core_server::directory::sharded_path(&root.join("data"), id(10))
        .join("space.sqlite");
    // Checkpoint the WAL and leave the recovery marker of an active space.
    commonfabric_core_store::binding::Store::open(&path)
        .unwrap()
        .park()
        .unwrap();
    rusqlite::Connection::open(root.join("catalog.sqlite"))
        .unwrap()
        .execute(
            "INSERT OR IGNORE INTO active(space_id,owner) VALUES(?,?)",
            [id(10), id(1)],
        )
        .unwrap();
    fs::write(path, b"damaged").unwrap();
    let server = Server::start(temp.path(), 99).await;
    let (mut socket, binding) = signed_socket(&server).await;
    Described::decode(&exchange(&mut socket, describe(11, good, 3)).await).unwrap();
    let (_, save) = signed_install(&binding, 1, None);
    let bytes = exchange(&mut socket, save.encode().unwrap()).await;
    assert!(matches!(
        SourceMessage::decode(&bytes),
        Some(SourceMessage::SavePatternResult {
            result: SaveResult::Busy { .. },
            ..
        })
    ));
    let query = OutcomeQuery {
        request_id: 8,
        space_id: id(10),
        target: installation_target(None),
        client_event_id: [7; 32],
    };
    let bytes = exchange(&mut socket, query.encode().unwrap()).await;
    assert!(matches!(
        ServerMessage::decode(&bytes).unwrap(),
        ServerMessage::Refusal(RefusalMessage {
            request_id: 8,
            reason: Refusal::Busy { .. },
            ..
        })
    ));

    let mut signed = wire::Signed {
        request_id: 4,
        session_slot: 0,
        space: key(10).public_key().to_vec(),
        body: wire::Body::Invoke(wire::Invocation {
            branch: None,
            client_event_id: vec![33; 32],
            event_seq: 2,
            created_at_ms: now(),
            action: wire::Action::Event(Box::new(wire::Event {
                target: wire::Target {
                    instance,
                    handler: SpaceVerbId::Remove as u32,
                    owning_row: None,
                },
                plan_hash,
                arguments: commonfabric_core_abi::space::arguments(
                    &[(1, call::Value::Bytes(good.to_vec()))].into(),
                )
                .unwrap(),
                authority: wire::Authority::Ordinary,
                session_scope_values: vec![],
                dependencies: vec![],
                after_burst_id: None,
                sealed_burst: None,
                statement: vec![],
            })),
        }),
        signature: vec![],
    };
    let payload = signed
        .payload(binding.session_anchor, None, sha256)
        .unwrap();
    signed.signature = key(1).try_sign_cose(&payload).unwrap().to_vec();
    let bytes = exchange(&mut socket, signed.encode().unwrap()).await;
    let (reply, _) = FrameMessage::decode_batch(&bytes).expect("expected a reply frame");
    assert!(
        matches!(&reply.replies[0].kind, Outcome::Busy { .. }),
        "{reply:?}"
    );
    Described::decode(&exchange(&mut socket, describe(11, good, 5)).await).unwrap();
    drop(socket);
    server.stop().await;
}

const MEMBERSHIP: &str = r#"
import {pattern,handler,space,UI,type Default,type Principal,type PatternState} from "@commonfabric/pattern-language";
type State = {ben:Principal; roster:Default<string,"empty">};
const invite = handler<void,State>((_,s)=>{s.roster="invited"; space().give(s.ben,"writer");});
const mismatch = handler<void,State>((_,s)=>{s.roster="mismatch"; space().give(s.ben,"owner");});
const remove = handler<void,State>((_,s)=>{s.roster="removed"; space().take(s.ben);});
const depart = handler<void,State>((_,s)=>{s.roster="departed"; space().leave();});
export default pattern((s:PatternState<State>)=>{
    const act={act:"give",role:"writer",space:"here",subject:s.ben} as const;
    const removal={act:"take",space:"here",subject:s.ben} as const;
    return {roster:s.roster, depart:depart(s), [UI]:<div data-ui-pattern="Family" data-ui-event-integrity="Family">
      <button data-ui-action="Invite" discloses={[act]} onClick={invite(s)}><cf-access value={act}/></button>
      <button data-ui-action="Mismatch" discloses={[act]} onClick={mismatch(s)}><cf-access value={act}/></button>
      <button data-ui-action="Remove" discloses={[removal]} onClick={remove(s)}><cf-access value={removal}/></button>
    </div>};
});
"#;

/// A signed control changes both the roster and the actual readers in one turn.
#[tokio::test]
async fn a_membership_press_commits_the_shown_role_and_the_roster_together() {
    use commonfabric_core_ir::plan::{EventBindingTarget, SinkClass, decode_executable};
    use commonfabric_core_kernel::trusted::interaction::Act;
    let dir = tempfile::tempdir().unwrap();
    let (server, mut owner, target, instance, compiled) =
        install_page(dir.path(), MEMBERSHIP, 60_000).await;
    let plan = decode_executable(&compiled.plan_bytes).unwrap();
    let template = plan
        .templates
        .values()
        .find(|t| t.has_reviewed_event())
        .unwrap();
    let view = compiled.updated_lock.views.active[&format!("{}.roster", compiled.root)];
    commit(
        &mut owner,
        target,
        41,
        SpaceVerb::Grant(person(2), Role::Writer),
    )
    .await;
    let ben = did(&id(4));
    for (signer, node, committed, member, expected) in [
        (2, 0, false, false, "empty"),
        (1, 1, false, false, "empty"),
        (1, 0, true, true, "invited"),
        (1, 2, true, false, "removed"),
        (1, 0, true, true, "invited"),
    ] {
        let (browser, session) = signed_socket_as(&server, signer).await;
        let (browser, first) = socket::subscription(
            browser,
            target.0.to_vec(),
            instance.to_vec(),
            true,
            template.view.0,
        )
        .await;
        let mut page = press::SignedPage {
            socket: browser,
            session,
            first,
            signer,
            space: 10,
            clock_ms: 0,
        };
        let sites = template.reviewed_sites();
        let EventBindingTarget::Reviewed { discloses, .. } = &sites[&node].event.target else {
            panic!()
        };
        let shown: Vec<_> = discloses
            .iter()
            .map(|h| {
                let SinkClass::ComponentProperty { property } = &template.holes[h].sink else {
                    panic!()
                };
                match property.index_key() {
                    b"accessAct" if node == 2 => "take",
                    b"accessAct" => "give",
                    b"accessRole" => "writer",
                    b"accessSubject" => ben.as_str(),
                    b"accessSpace" => "here",
                    _ => panic!(),
                }
            })
            .collect();
        let verb = if node == 2 {
            SpaceVerb::Revoke(person(4))
        } else {
            SpaceVerb::Grant(person(4), Role::Writer)
        };
        let signed = page.sign_acts(
            press::Press {
                plan: &plan,
                hash: compiled.plan_hash,
                template,
                node,
                shown: &shown,
                typed: None,
                sends: None,
                sequence: 1,
            },
            vec![Act {
                space: target.0,
                verb: verb.id() as u32,
                terms: verb.arguments(),
            }],
        );
        let reply = exchange(&mut page.socket, signed.encode().unwrap()).await;
        let (frame, _) = FrameMessage::decode_batch(&reply).unwrap();
        assert_eq!(
            matches!(&frame.outcomes[0].kind, Outcome::Committed { .. }),
            committed,
            "{frame:?}"
        );
        let check = async |signer, expected: &str, allowed| {
            let mut tab = server.connect(signer).await;
            let response = exchange(&mut tab, subscription(target.0, instance, view)).await;
            let result = ServerMessage::decode(&response).unwrap();
            if allowed {
                let ServerMessage::First(first) = result else {
                    panic!("{result:?}")
                };
                let bytes: Vec<_> = expected.encode_utf16().flat_map(u16::to_le_bytes).collect();
                assert!(first.rows.windows(bytes.len()).any(|v| v == bytes));
            } else {
                assert!(matches!(result, ServerMessage::Refusal(_)), "{result:?}");
            }
        };
        check(1, expected, true).await;
        check(4, expected, member).await;
    }
    subscribe(&mut owner, (target.0, instance), view).await;
    let mut ben = server.connect(4).await;
    subscribe(&mut ben, (target.0, instance), view).await;
    let leave = EventMessage {
        handler: compiled.updated_lock.exports.active[&format!("verb:{}.depart", compiled.root)],
        instance: instance.to_vec(),
        ..event(
            target,
            51,
            SpaceVerbId::Leave,
            SpaceVerb::Leave.arguments(),
            None,
        )
    };
    assert_committed(&invoke(&mut ben, leave).await);
    let reply = exchange(&mut ben, subscription(target.0, instance, view)).await;
    assert!(matches!(
        ServerMessage::decode(&reply).unwrap(),
        ServerMessage::Refusal(_)
    ));
    let (update, _) = FrameMessage::decode_batch(&receive(&mut owner).await).unwrap();
    let change = update.deltas.iter().find(|d| d.sub_id == view).unwrap();
    let departed: Vec<_> = "departed"
        .encode_utf16()
        .flat_map(u16::to_le_bytes)
        .collect();
    assert!(change.delta.windows(departed.len()).any(|v| v == departed));
    let shown = subscribe(&mut server.connect(1).await, (target.0, instance), view).await;
    assert!(shown.rows.windows(departed.len()).any(|v| v == departed));
    server.stop().await;
}
