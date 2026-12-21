#![cfg(feature = "tooling")]

use commonfabric_core_protocol::{
    presence::*,
    session::{Control, Limits, Routing, SIGNATURE_BYTES},
    wire::Writer,
};

const ROOM: Room = Room {
    space: [1; 32],
    owner: Owner::Row([2; 32]),
    field: 513,
    channel: Channel::Caret,
};

#[test]
fn shared_presence_vectors() {
    let mut vectors = include_str!("presence.hex").lines();
    for (session, value) in [(5, Some(vec![4, 5])), (0, None), (0, Some(vec![]))] {
        let m = Present {
            room: ROOM,
            sub_id: 7,
            label: vec![3],
            value,
        };
        let route = Routing {
            session,
            ..Default::default()
        };
        let bytes = route.attach(m.encode().unwrap()).unwrap();
        assert_eq!(hex(&bytes), vectors.next().unwrap());
        assert_eq!(Routing::decode(&bytes), Some(route));
        assert_eq!(Present::decode(&bytes), Some(m));
        assert_eq!(Presence::decode(&bytes), None);
    }
    for update in [
        Update::Delta {
            changed: vec![Entry {
                number: 9007199254740993,
                principal: [3; 32],
                value: vec![6],
            }],
            removed: vec![2],
        },
        Update::Refused,
        Update::NotRelayed,
    ] {
        let m = Presence { room: ROOM, update };
        let bytes = m.encode().unwrap();
        assert_eq!(hex(&bytes), vectors.next().unwrap());
        assert_eq!(Presence::decode(&bytes), Some(m));
        assert_eq!(Present::decode(&bytes), None);
    }
    assert_eq!(vectors.next(), None);
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut s = String::new();
    for b in bytes {
        write!(s, "{b:02x}").unwrap();
    }
    s
}

#[test]
fn skips_extensions_and_rejects_ambiguous_updates() {
    let m = Presence {
        room: ROOM,
        update: Update::Refused,
    };
    let mut bytes = m.encode().unwrap();
    let tail = bytes.split_off(14);
    let mut w = Writer::message(PRESENCE);
    w.u32(3).unwrap();
    w.bytes(&tail).unwrap();
    w.byte(99).unwrap();
    w.u32(0).unwrap();
    let mut extended = w.finish_fields();
    assert_eq!(Presence::decode(&extended), Some(m));
    let n = extended.len();
    extended[n - 5] = 2;
    assert_eq!(Presence::decode(&extended), None);
    extended.pop();
    assert_eq!(Presence::decode(&extended), None);
    for removed in [vec![0], vec![3, 3]] {
        assert_eq!(
            Presence {
                room: ROOM,
                update: Update::Delta {
                    changed: vec![],
                    removed
                }
            }
            .encode(),
            None
        );
    }
}

#[test]
fn welcome_negotiates_all_five_bounds_atomically() {
    let control = Control::Welcome {
        offers: vec![FEATURE.into()],
        principal: "a".repeat(57),
        expires: 5,
        renewal_nonce: [0; 16],
        retry_window_ms: 7,
        limits: Limits {
            message: 100000,
            max_event_bytes: None,
            max_value_bytes: None,
            window: 1,
            events_per_second: 2,
        },
        token: [0; 32],
        server_key: None,
        server_signature: commonfabric_core_protocol::cose::sign1(&[0; SIGNATURE_BYTES]),
    };
    let limits = PresenceLimits {
        max_presence_bytes: 256,
        max_presence_rate_per_sec: 30,
        max_room_entries: 200,
        max_principal_room_entries: 2,
        presence_flush_interval_ms: 16,
    };
    let bytes = control.encode_with_presence(Some(limits)).unwrap();
    assert!(hex(&bytes).ends_with("0c14000000000100001e000000c80000000200000010000000"));
    assert_eq!(
        Control::decode_with_presence(&bytes),
        Some((control.clone(), Some(limits)))
    );
    assert_eq!(Control::decode(&bytes), Some(control.clone()));
    assert_eq!(
        Control::decode_with_presence(&control.encode().unwrap()),
        Some((control.clone(), None))
    );
    assert!(
        control
            .encode_with_presence(Some(PresenceLimits {
                max_room_entries: 65536,
                ..limits
            }))
            .is_none()
    );
}
