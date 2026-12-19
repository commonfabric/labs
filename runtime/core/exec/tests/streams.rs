//! Streaming through the kernel, browser change list and durable row binding.
#![cfg(not(target_arch = "wasm32"))]

use std::collections::BTreeMap;

use commonfabric_core_exec::{
    Value,
    cfc::Access,
    client::BrowserCore,
    render::{Change, InstanceRef},
    streams::*,
};
use commonfabric_core_ir::plan::{HoleId, TypeDef};
use commonfabric_core_kernel::{
    Atom, Clearance, FactoredLabel, IntegrityAtom, Label, LabelDictionary, MemoPosition,
};
use commonfabric_core_store::{
    binding::{Row, RowLabels, Store},
    labels::LabelStore,
    schema::{self, RelationKey},
};

#[path = "../../tests/browser/fixture.rs"]
mod fixture;

const ID: StreamId = [1; 32];

fn secret() -> Label {
    Label {
        confidentiality: vec![vec![Atom::User("reader".into())]],
        integrity: vec![IntegrityAtom::PolicyCertified {
            policy_id: "sink".into(),
            enforcer: None,
        }],
    }
}

fn request(id: StreamId) -> StreamRequest {
    StreamRequest {
        id,
        response_label: secret(),
        max_response_bytes: 8192,
        expires_at_ms: 100,
    }
}

fn target(subscription: u32) -> StreamTarget {
    StreamTarget {
        subscription,
        instance: InstanceRef::Explicit(1),
        hole: HoleId(0),
    }
}

fn clearance(position: MemoPosition) -> (Clearance, Clearance) {
    let facts = secret().confidentiality.remove(0);
    Access {
        display: facts.clone(),
        facts,
        ..Default::default()
    }
    .clearances(0, position)
}

#[derive(Default)]
struct Sessions {
    labels: LabelDictionary,
    access: BTreeMap<u32, (Clearance, Clearance)>,
    frames: Vec<(u32, String, Option<String>)>,
    now: i64,
}

impl Sessions {
    fn new() -> Self {
        let (viewer, display) = clearance(MemoPosition::default());
        let (denied, screen) = Access::default().clearances(0, MemoPosition::default());
        Self {
            access: [
                (1, (viewer.clone(), display.clone())),
                (2, (viewer.clone(), display.clone())),
                (3, (viewer, screen)),
                (4, (denied, display)),
            ]
            .into(),
            ..Default::default()
        }
    }

    fn turn<T>(&mut self, run: impl FnOnce(&mut Displays<'_>) -> T) -> T {
        run(&mut Displays {
            now_ms: self.now,
            labels: &mut self.labels,
            clearances: &self.access,
            send: &mut |frame| {
                self.frames.push((
                    frame.target.subscription,
                    frame.text.into(),
                    frame.chunk.map(String::from),
                ))
            },
        })
    }
}

fn start(displays: &mut Displays<'_>) -> Streams {
    let mut streams = Streams::default();
    assert_eq!(streams.open(request(ID), target(1), displays), Ok(None));
    assert_eq!(streams.state(ID), Some(StreamState::Open));
    streams
}

#[test]
fn five_hundred_parts_reach_both_displays_before_one_labeled_transaction() {
    let dir = std::env::temp_dir().join(format!("core-streams-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut store = Store::open(dir.join("space")).unwrap();
    let mut plan = fixture::fixture();
    plan.types[fixture::INT.0 as usize] = TypeDef::Bytes;
    let relation = RelationKey {
        lineage: plan.header.lineage,
        relation: fixture::REL,
    };
    store.install_plan(&plan).unwrap();
    let indexes = store.indexes(relation).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    store.take_work();

    let mut sessions = Sessions::new();
    let mut expected = String::new();
    let mut streams = sessions.turn(start);
    sessions.turn(|d| {
        streams.mount(ID, target(2), d).unwrap();
        streams.mount(ID, target(3), d).unwrap();
        streams.mount(ID, target(4), d).unwrap();
    });
    for n in 0..500 {
        let part = format!("{n}🌿");
        expected.push_str(&part);
        assert_eq!(
            sessions.turn(|d| streams.chunk(ID, part.as_bytes(), &secret(), d)),
            None
        );
        assert_eq!(sessions.frames.len(), 2);
        for (sub, text, chunk) in sessions.frames.drain(..) {
            assert!(matches!(sub, 1 | 2));
            assert_eq!(text, expected);
            assert_eq!(chunk.as_ref(), Some(&part));
        }
    }
    let chunk_commits = store.take_work().transactions;
    assert_eq!(chunk_commits, 0);
    let done = sessions.turn(|d| streams.end(ID, Ok(b"!"), d)).unwrap();
    expected.push('!');
    assert_eq!(done.state, StreamState::Ended);
    assert_eq!(done.id, ID);
    assert_eq!(done.response_label, secret());
    assert_eq!(done.bytes.as_deref(), Some(expected.as_bytes()));
    assert!(sessions.frames.is_empty());
    assert_eq!(streams.state(ID), None);
    assert_eq!(sessions.turn(|d| streams.end(ID, Ok(b""), d)), None);

    labels
        .write(&mut store, |tx| {
            let class = tx.intern_class(done.response_label)?;
            tx.upsert_row(
                relation,
                &Row {
                    id: done.id,
                    partition: 0,
                    owner: [0; 32],
                    issuer: None,
                    labels: RowLabels {
                        existence: class,
                        derived: class,
                        integrity: class,
                        ..Default::default()
                    },
                    expiry: None,
                    version: 1,
                    occurrence: None,
                    fields: [(fixture::KEY.0, schema::Value::Bytes(done.bytes.unwrap()))].into(),
                    field_labels: [(fixture::KEY.0, class)].into(),
                    reference_labels: Default::default(),
                    visibility: indexes.into_iter().map(|index| (index, class)).collect(),
                },
            )
        })
        .unwrap();
    assert_eq!(store.take_work().transactions, 1);
    let row = store
        .reader()
        .unwrap()
        .read(|snapshot| snapshot.get(relation, &ID))
        .unwrap()
        .unwrap();
    assert_eq!(
        row.fields[&fixture::KEY.0],
        schema::Value::Bytes(expected.into_bytes())
    );
    assert_eq!(row.labels.existence, row.field_labels[&fixture::KEY.0]);
    assert_eq!(
        LabelStore::open(&store)
            .unwrap()
            .class_shape(row.labels.existence),
        Some(&FactoredLabel::try_from(secret()).unwrap())
    );
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn kind_seven_replaces_a_mounted_text_hole_with_the_exact_utf8_prefix() {
    let mut plan = fixture::fixture();
    fixture::scan_template(&mut plan, fixture::REL, fixture::ROW);
    let mut client = BrowserCore::default();
    client.first(fixture::baseline(&plan)).unwrap();
    let initial = client.tick(0.).unwrap();
    let instance = initial
        .changes
        .iter()
        .find_map(|change| match change {
            Change::SetHole { instance, .. } => Some(instance.clone()),
            _ => None,
        })
        .unwrap();
    let mut sessions = Sessions::new();
    let mut streams = Streams::default();
    let mut seq = 1;
    let mut values = Vec::new();
    let mut displays = Displays {
        now_ms: 1,
        labels: &mut sessions.labels,
        clearances: &sessions.access,
        send: &mut |frame| {
            seq += 1;
            let t = frame.target;
            client
                .stream(
                    seq,
                    t.subscription,
                    t.instance.clone(),
                    t.hole,
                    frame.text.into(),
                )
                .unwrap();
            let batch = client.tick(seq as f64).unwrap();
            let [
                Change::SetHole {
                    instance: actual,
                    hole: HoleId(0),
                    value,
                },
            ] = batch.changes.as_slice()
            else {
                panic!("expected one hole update")
            };
            assert_eq!(actual, &instance);
            values.push((*value.value).clone());
        },
    };
    assert_eq!(
        streams.open(
            request(ID),
            StreamTarget {
                instance: instance.clone(),
                ..target(1)
            },
            &mut displays
        ),
        Ok(None)
    );
    for bytes in [b"<b>\xf0".as_slice(), b"\x9f", b"\x8c\xbf", b"</b>"] {
        assert_eq!(streams.chunk(ID, bytes, &secret(), &mut displays), None);
    }
    let done = streams.end(ID, Ok(b""), &mut displays).unwrap();
    assert_eq!(done.bytes.unwrap(), "<b>🌿</b>".as_bytes());
    assert_eq!(
        values,
        ["<b>", "<b>🌿", "<b>🌿</b>"].map(|s| Value::Text(s.into()))
    );
}

#[test]
fn denied_worlds_have_no_prefix_delta_reset_or_terminal_frame() {
    for parts in [vec![], vec!["x"], vec!["longer", "🌿", "private"]] {
        for cancel in [false, true] {
            let mut sessions = Sessions::new();
            sessions.turn(|d| {
                let mut streams = Streams::default();
                assert_eq!(streams.open(request(ID), target(3), d), Ok(None));
                for part in &parts {
                    assert_eq!(streams.chunk(ID, part.as_bytes(), &secret(), d), None);
                }
                streams.mount(ID, target(4), d).unwrap();
                streams.mount(ID, target(99), d).unwrap();
                assert_eq!(streams.chunk(ID, b"tail", &secret(), d), None);
                let done = if cancel {
                    streams.cancel(ID, d)
                } else {
                    streams.end(ID, Ok(b""), d)
                };
                assert!(done.is_some());
                assert_eq!(streams.state(ID), None);
            });
            assert_eq!(sessions.frames, vec![]);
        }
    }
}

#[test]
fn a_grant_change_fences_stale_clearances_and_resets_only_cleared_mounts() {
    let mut sessions = Sessions::new();
    let mut streams = sessions.turn(start);
    sessions.turn(|d| {
        streams.mount(ID, target(2), d).unwrap();
        assert_eq!(streams.chunk(ID, b"a", &secret(), d), None);
    });
    assert_eq!(sessions.frames.len(), 2);
    sessions.frames.clear();
    let next = MemoPosition {
        grants: 1,
        policy: 0,
    };
    sessions.labels.advance_positions(next).unwrap();
    sessions.access.insert(2, clearance(next));
    sessions.turn(|d| assert_eq!(streams.chunk(ID, b"b", &secret(), d), None));
    sessions
        .access
        .insert(1, Access::default().clearances(0, next));
    sessions.turn(|d| {
        streams.mount(ID, target(1), d).unwrap();
        assert_eq!(streams.chunk(ID, b"c", &secret(), d), None);
        assert_eq!(streams.cancel(ID, d).unwrap().state, StreamState::Canceled);
    });
    assert_eq!(
        sessions.frames,
        [
            (2, "ab".into(), Some("b".into())),
            (2, "abc".into(), Some("c".into())),
            (2, "".into(), None),
        ]
    );
}

#[test]
fn supersession_resets_the_hole_and_ignores_late_chunks_and_end() {
    let mut sessions = Sessions::new();
    sessions.turn(|d| {
        let mut streams = start(d);
        let next = [2; 32];
        assert_eq!(streams.chunk(ID, b"old", &secret(), d), None);
        assert!(streams.open(request(ID), target(1), d).is_err());
        let old = streams.open(request(next), target(1), d).unwrap().unwrap();
        assert_eq!(old.id, ID);
        assert_eq!(old.state, StreamState::Canceled);
        assert_eq!(old.bytes, None);
        assert_eq!(streams.state(ID), None);
        assert_eq!(streams.chunk(ID, b"late", &secret(), d), None);
        assert_eq!(streams.chunk(next, b"new", &secret(), d), None);
        assert_eq!(streams.end(ID, Ok(b"late"), d), None);
        assert_eq!(
            streams.end(next, Ok(b""), d).unwrap().bytes.unwrap(),
            b"new"
        );
    });
    assert_eq!(
        sessions.frames,
        [
            (1, "old".into(), Some("old".into())),
            (1, "".into(), None),
            (1, "new".into(), Some("new".into())),
        ]
    );
}

#[test]
fn reconnect_replaces_the_prefix_and_closing_the_last_mount_cancels() {
    let mut sessions = Sessions::new();
    sessions.turn(|d| {
        let mut streams = start(d);
        assert_eq!(streams.chunk(ID, b"a", &secret(), d), None);
        streams.disconnect(1);
        assert_eq!(streams.chunk(ID, b"b", &secret(), d), None);
        streams.mount(ID, target(1), d).unwrap();
        streams.mount(ID, target(2), d).unwrap();
        assert!(streams.close(1, d).is_empty());
        assert_eq!(streams.chunk(ID, b"c", &secret(), d), None);
        let closed = streams.close(2, d);
        assert_eq!(closed.len(), 1);
        assert_eq!(closed[0].state, StreamState::Canceled);
        assert_eq!(streams.state(ID), None);
        assert!(streams.mount(ID, target(1), d).is_err());
        assert_eq!(streams.chunk(ID, b"late", &secret(), d), None);
    });
    assert_eq!(
        sessions.frames,
        [
            (1, "a".into(), Some("a".into())),
            (1, "ab".into(), None),
            (2, "ab".into(), None),
            (2, "abc".into(), Some("c".into())),
        ]
    );
}

#[test]
fn byte_limit_includes_partial_scalars_and_the_terminal_tail() {
    for terminal in [false, true] {
        let mut sessions = Sessions::new();
        sessions.turn(|d| {
            let mut streams = Streams::default();
            let bounded = StreamRequest {
                max_response_bytes: 4,
                ..request(ID)
            };
            assert_eq!(streams.open(bounded, target(1), d), Ok(None));
            assert_eq!(streams.chunk(ID, b"x\xf0", &secret(), d), None);
            let rest = b"\x9f\x8c\xbf";
            let done = if terminal {
                streams.end(ID, Ok(rest), d)
            } else {
                streams.chunk(ID, rest, &secret(), d)
            }
            .unwrap();
            assert_eq!(done.state, StreamState::Failed(StreamError::TooLarge));
            assert_eq!(done.bytes, None);
            assert_eq!(streams.state(ID), None);
            assert_eq!(streams.end(ID, Ok(b""), d), None);
        });
        assert_eq!(
            sessions.frames,
            [(1, "x".into(), Some("x".into())), (1, "".into(), None)]
        );
    }
    Sessions::new().turn(|d| {
        let mut streams = Streams::default();
        let bounded = StreamRequest {
            max_response_bytes: 4,
            ..request(ID)
        };
        assert_eq!(streams.open(bounded, target(1), d), Ok(None));
        assert_eq!(streams.chunk(ID, b"\xf0", &secret(), d), None);
        let done = streams.end(ID, Ok(b"\x9f\x8c\xbf"), d).unwrap();
        assert_eq!(done.bytes.unwrap(), "🌿".as_bytes());
    });
}

#[test]
fn malformed_text_label_changes_and_connector_errors_discard_partial_data() {
    for error in [
        StreamError::InvalidUtf8,
        StreamError::LabelMismatch,
        StreamError::Connector,
    ] {
        let mut sessions = Sessions::new();
        sessions.turn(|d| {
            let mut streams = start(d);
            assert_eq!(streams.chunk(ID, b"partial", &secret(), d), None);
            let done = match error {
                StreamError::InvalidUtf8 => streams.chunk(ID, b"x\xff", &secret(), d),
                StreamError::LabelMismatch => streams.chunk(ID, b"public", &Label::default(), d),
                _ => streams.end(ID, Err(error), d),
            }
            .unwrap();
            assert_eq!(done.state, StreamState::Failed(error));
            assert_eq!(done.response_label, secret());
            assert_eq!(done.bytes, None);
            assert_eq!(streams.cancel(ID, d), None);
        });
        assert_eq!(
            sessions.frames,
            [
                (1, "partial".into(), Some("partial".into())),
                (1, "".into(), None)
            ]
        );
    }
    Sessions::new().turn(|d| {
        let mut streams = start(d);
        assert_eq!(streams.chunk(ID, b"\xe2", &secret(), d), None);
        let done = streams.end(ID, Ok(b""), d).unwrap();
        assert_eq!(done.state, StreamState::Failed(StreamError::InvalidUtf8));
        assert_eq!(done.bytes, None);
    });
}

#[test]
fn deadlines_apply_to_quiet_connectors_late_mounts_chunks_and_end() {
    for action in ["idle", "chunk", "end"] {
        let mut sessions = Sessions::new();
        let mut streams = sessions.turn(start);
        sessions.turn(|d| {
            assert!(streams.expire(d).is_empty());
            assert_eq!(streams.chunk(ID, b"a", &secret(), d), None);
        });
        sessions.now = 100;
        sessions.turn(|d| {
            assert!(streams.mount(ID, target(2), d).is_err());
            let done = match action {
                "idle" => streams.expire(d).pop(),
                "chunk" => streams.chunk(ID, b"late", &secret(), d),
                _ => streams.end(ID, Ok(b""), d),
            }
            .unwrap();
            assert_eq!(done.state, StreamState::Failed(StreamError::Expired));
            assert_eq!(done.bytes, None);
            assert_eq!(streams.state(ID), None);
            assert!(streams.expire(d).is_empty());
        });
        assert_eq!(
            sessions.frames,
            [(1, "a".into(), Some("a".into())), (1, "".into(), None)]
        );
    }
}

#[test]
fn supersession_finds_a_disconnected_owner_without_signaling_a_hidden_replacement() {
    let mut sessions = Sessions::new();
    sessions.turn(|d| {
        let mut streams = Streams::default();
        let public = StreamRequest {
            response_label: Label::default(),
            ..request(ID)
        };
        assert_eq!(streams.open(public, target(1), d), Ok(None));
        let other = StreamTarget {
            hole: HoleId(1),
            ..target(3)
        };
        streams.mount(ID, other, d).unwrap();
        assert_eq!(streams.chunk(ID, b"public", &Label::default(), d), None);
        streams.disconnect(1);
        let new = [2; 32];
        let old = streams.open(request(new), target(2), d).unwrap().unwrap();
        assert_eq!(old.state, StreamState::Canceled);
        assert_eq!(streams.chunk(ID, b"late", &Label::default(), d), None);
        assert_eq!(streams.chunk(new, b"private", &secret(), d), None);
        assert_eq!(
            streams.end(new, Ok(b""), d).unwrap().state,
            StreamState::Ended
        );
    });
    assert_eq!(
        sessions.frames,
        [
            (1, "public".into(), Some("public".into())),
            (3, "public".into(), Some("public".into())),
            (2, "private".into(), Some("private".into())),
        ]
    );
}

#[test]
fn a_new_display_grant_replays_only_on_an_authorized_mount() {
    let mut sessions = Sessions::new();
    let mut streams = sessions.turn(start);
    sessions.turn(|d| {
        streams.mount(ID, target(3), d).unwrap();
        assert_eq!(streams.chunk(ID, b"prefix", &secret(), d), None);
        streams.disconnect(1);
    });
    let next = MemoPosition {
        grants: 1,
        policy: 1,
    };
    sessions.labels.advance_positions(next).unwrap();
    sessions.access.insert(3, clearance(next));
    sessions.turn(|d| {
        streams.mount(ID, target(3), d).unwrap();
        assert_eq!(streams.chunk(ID, b"!", &secret(), d), None);
        assert!(streams.close(3, d).is_empty());
        assert_eq!(streams.close(1, d).len(), 1);
        assert_eq!(streams.state(ID), None);
    });
    assert_eq!(
        sessions.frames,
        [
            (1, "prefix".into(), Some("prefix".into())),
            (3, "prefix".into(), None),
            (3, "prefix!".into(), Some("!".into())),
        ]
    );
}
