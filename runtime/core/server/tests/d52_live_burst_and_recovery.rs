//! Signed deployment sockets, crash recovery and live SPACE contracts.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::session::{ClientKind, Control, Open};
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

use commonfabric_core_identity::{session_anchor, sha256};
use commonfabric_core_protocol::interaction as wire;

async fn authenticate(
    s: &mut Socket,
    server: &Server,
    challenge: &[u8],
    slot: u16,
) -> wire::Session {
    let Control::Challenge {
        nonce, identity, ..
    } = Control::decode(challenge).unwrap()
    else {
        panic!("challenge")
    };
    let client_nonce = [11; 16];
    let open = Control::Open(Open {
        kind: ClientKind::Row,
        understands: vec!["base".into()],
        requires: vec![],
        client_nonce,
        signing_key: key(1).did().to_string(),
        signature: key(1)
            .try_sign(&open_bytes(&nonce, &identity, &server.addr.to_string()))
            .unwrap()
            .to_vec(),
        chain: vec![],
        scope: None,
        client: None,
    });
    let binding = wire::Session::decode(&exchange(s, open.encode().unwrap()).await).unwrap();
    assert_eq!(binding.session_slot, slot);
    assert_eq!(
        binding.session_anchor,
        session_anchor(&identity, &nonce, &client_nonce, key(1).public_key())
    );
    binding
}

#[tokio::test]
async fn t_conn_16_and_space_12_signed_grant_has_no_preflight_and_slots_are_isolated() {
    use commonfabric_core_protocol::{
        describe::{Describe, Described},
        session::Further,
    };
    let temp = tempfile::tempdir().unwrap();
    let server = Server::start(temp.path(), 99).await;
    let mut request = format!("ws://{}/ws", server.addr)
        .into_client_request()
        .unwrap();
    request
        .headers_mut()
        .insert("sec-websocket-protocol", PROTOCOL.parse().unwrap());
    let (inner, _) = connect_async(request).await.unwrap();
    let mut s = Socket {
        inner,
        instance: [0; 32],
    };
    let challenge = receive(&mut s).await;
    let a = authenticate(&mut s, &server, &challenge, 0).await;
    let challenge = exchange(&mut s, Further.encode()).await;
    let b = authenticate(&mut s, &server, &challenge, 1).await;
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
    let mut signed = wire::Signed {
        request_id: 3,
        session_slot: 0,
        space: key(10).public_key().to_vec(),
        body: wire::Body::Invoke(wire::Invocation {
            branch: None,
            client_event_id: vec![33; 32],
            event_seq: 1,
            created_at_ms: now(),
            action: wire::Action::Event(Box::new(wire::Event {
                target: wire::Target {
                    instance,
                    handler: 1,
                    owning_row: None,
                },
                plan_hash,
                arguments: SpaceVerb::Grant(person(2), Role::Reader).arguments(),
                authority: wire::Authority::Space(2),
                session_scope_values: vec![],
                dependencies: vec![],
                after_burst_id: None,
                sealed_burst: None,
            })),
        }),
        signature: vec![],
    };
    let payload = signed.payload(a.session_anchor, None, sha256).unwrap();
    assert!(payload.starts_with(b"cf-space-gesture-v2\0"));
    signed.signature = key(1).try_sign(&payload).unwrap()[1952..].to_vec();
    for _ in 0..2 {
        let bytes = exchange(&mut s, signed.encode().unwrap()).await;
        let (reply, _) = FrameMessage::decode_batch(&bytes).unwrap();
        assert!(
            matches!(reply.outcomes[0].kind, Outcome::Committed { .. }),
            "{reply:?}"
        );
    }
    let mut ordinary = signed.clone();
    let wire::Body::Invoke(i) = &mut ordinary.body else {
        unreachable!()
    };
    i.client_event_id = vec![34; 32];
    i.event_seq = 2;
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
    ordinary.signature = key(1).try_sign(&payload).unwrap()[1952..].to_vec();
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
    let bytes = exchange(&mut s, micro[0].clone()).await;
    let (invalid, _) = FrameMessage::decode_batch(&bytes).unwrap();
    assert!(
        matches!(&invalid.replies[0].kind,Outcome::Rejected{reason} if reason.class()==ReasonClass::Invalid)
    );
    let seal = setter.seal(&signer, 15).unwrap();
    let expired = wire::Failure::decode(&exchange(&mut s, seal).await).unwrap();
    assert_eq!(expired.reason, wire::Reason::ExpiredBurst([11; 16]));
    assert_eq!(expired.seq, invalid.seq + 1);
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
    other.signature = signer.try_sign(&wrong_space).unwrap()[1952..].to_vec();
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
