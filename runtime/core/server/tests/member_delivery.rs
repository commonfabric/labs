//! Exercises cross-plan dispatch and the stock browser protocol over live sockets.
#![cfg(not(target_arch = "wasm32"))]
#![forbid(unsafe_code)]

#[allow(dead_code)]
#[path = "../../tests/browser/fixture.rs"]
mod fixture;
#[allow(dead_code)]
#[path = "support/installed.rs"]
mod installed;
#[path = "support/member.rs"]
mod member;
#[allow(dead_code)]
#[path = "support/socket.rs"]
mod socket;

use commonfabric_core_abi::Core;
use commonfabric_core_exec::{Datum, Reference, Value, client::Event};
use commonfabric_core_ir::{identity::Id, plan::*};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_server::{http::PlanAssets, protocol::*};
use commonfabric_core_store::{
    binding::Store,
    schema::{RelationKey, Value as Stored},
};
use fixture::*;
use futures_util::SinkExt;
use socket::*;
use std::{
    fs,
    time::{SystemTime, UNIX_EPOCH},
};
use tokio::time::timeout;
use tokio_tungstenite::tungstenite::Message;

async fn call(socket: &mut Socket, hash: PlanHash, id: u8, handle: Id) -> Outcome {
    let public = LabelDictionary::new().public();
    let event = Event {
        subscription: 1,
        id: event_id(&[id]),
        space: installed::id(1).to_vec(),
        instance: socket.instance.to_vec(),
        plan: hash,
        handler: HandlerId(0),
        target: None,
        causes: Default::default(),
        session_values: Default::default(),
        spare_values: Default::default(),
        owning_row: None,
        provenance: Default::default(),
        created_at: SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_millis() as f64,
        arguments: [
            (0, Datum::new(Value::Int(7), public.clone())),
            (
                1,
                Datum::new(Value::Reference(Reference::Handle(handle)), public),
            ),
        ]
        .into(),
        dependencies: vec![],
    };
    socket
        .send(Message::Binary(Core::encode_event(&event).unwrap().into()))
        .await
        .unwrap();
    outcome(socket, &[id]).await
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn member_sends_commit_both_plans_and_refresh_connected_viewers() {
    timeout(LIMIT, exercise(Call::Admitted)).await.unwrap();
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn missing_provider_caller_integrity_rolls_back_the_parent() {
    timeout(LIMIT, exercise(Call::Unproved)).await.unwrap();
}

// T-LABEL-38. The provider's button needs a press to add a row. Neither
// the caller nor the member can keep a new row when the call lacks it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_member_call_does_not_skip_the_review_that_a_verb_needs() {
    timeout(LIMIT, exercise(Call::Unreviewed)).await.unwrap();
}

fn require_press(plan: &mut ExecutablePlan) {
    let text = |value: &str| AtomParameter::Text {
        value: value.into(),
    };
    let writer = PolicyAtom {
        kind: atom_kind::REVIEWED_HANDLER,
        parameters: vec![
            AtomParameter::Int {
                value: HANDLER.0.into(),
            },
            text("Add"),
            text("Board"),
            AtomParameter::Tuple {
                values: vec![AtomParameter::certified(text("Board"))],
            },
        ],
        guards: Default::default(),
        evidence: Default::default(),
    };
    let policy = PolicyId(8);
    plan.policies.insert(
        policy,
        PolicyDef {
            confidentiality: Confidentiality {
                clauses: Default::default(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: Some(Confidentiality {
                clauses: [PolicyClause {
                    alternatives: [writer].into(),
                }]
                .into(),
            }),
        },
    );
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .write_ceiling = Some(policy);
    plan.interface.reviewed_writers.insert(HANDLER);
    let ty = TypeId(plan.types.len() as u32);
    plan.types.push(TypeDef::String);
    let TemplateNode::Element {
        events, attributes, ..
    } = &mut plan.templates.get_mut(&TemplateId(0)).unwrap().root
    else {
        unreachable!()
    };
    for (name, text) in [
        ("data-ui-action", "Add"),
        ("data-ui-pattern", "Board"),
        ("data-ui-event-integrity", "Board"),
    ] {
        let value = ConstantId(plan.constants.len() as u32);
        plan.constants.push(Constant::Value {
            ty,
            value: Literal::String { value: text.into() },
        });
        attributes.insert(name.into(), Attribute::Constant { value });
    }
    let event = events.values_mut().next().unwrap();
    event.target = EventBindingTarget::Reviewed {
        handler: HANDLER,
        node: 0,
        discloses: Default::default(),
    };
    event.prediction = Prediction::ConfirmedOnly;
}

#[derive(Clone, Copy, PartialEq)]
enum Call {
    Admitted,
    /// The verb requires integrity that the caller does not have.
    Unproved,
    Unreviewed,
}

async fn exercise(kind: Call) {
    let dir = tempfile::tempdir().unwrap();
    let public = dir.path().join("public");
    fs::create_dir(&public).unwrap();
    let db = installed::path(dir.path(), 1);
    let mut plans = member::plans();
    // The parent and both sends allocate at the same site in one ingress.
    let body = &mut plans[0].functions[1].body;
    body.instructions
        .push(body.instructions.last().unwrap().clone());
    if kind == Call::Unproved {
        let policy = PolicyId(8);
        plans[1].policies.insert(
            policy,
            PolicyDef {
                confidentiality: Confidentiality {
                    clauses: Default::default(),
                },
                integrity: IntegrityExpr::Atom {
                    atom: PolicyAtom {
                        kind: atom_kind::AUTHORED_BY,
                        parameters: vec![AtomParameter::Context {
                            value: ContextValue::Principal,
                        }],
                        guards: Default::default(),
                        evidence: Default::default(),
                    },
                },
                authorship: None,
                represented_principal: None,
                authorized_writers: None,
            },
        );
        plans[1]
            .interface
            .verbs
            .get_mut(&VerbId(0))
            .unwrap()
            .caller_requirements = Some(policy);
    }
    if kind == Call::Unreviewed {
        require_press(&mut plans[1]);
    }
    let [parent, child] = plans.each_ref().map(|p| executable_hash(p).unwrap());
    let paths = plans.each_ref().map(|p| {
        commonfabric_core_verify::verify_plan(p).unwrap();
        let path = dir
            .path()
            .join(format!("{}.plan", hex(&executable_hash(p).unwrap().0)));
        fs::write(&path, encode_executable(p).unwrap()).unwrap();
        path
    });
    installed::create(dir.path(), 1, &key(1), &plans[0]);
    let (child_id, seed) = member::install(&db, &plans[1]);
    installed::seed(
        dir.path(),
        1,
        &plans[0],
        PlanAssets::load(&paths).unwrap(),
        &[1, 2],
        serde_json::from_value(seed).unwrap(),
    );
    fs::create_dir_all(dir.path().join("spaces")).unwrap();
    let parking = r#"{"idle_ms":0,"sweep_ms":10}"#;
    fs::write(dir.path().join("spaces/parking.json"), parking).unwrap();
    let (addr, stop, task) = installed::serve_with_policy(dir.path(), Default::default()).await;
    let (mut sender, first) = connect_root(addr, parent, 1).await;
    let mut expected = 1u32.to_le_bytes().to_vec();
    expected.extend(child.0);
    expected.extend([1u32, 7, 1, 0].into_iter().flat_map(u32::to_le_bytes));
    expected.extend(1u32.to_le_bytes());
    expected.extend(child_id.as_bytes());
    expected.extend(child.0);
    assert!(first.dictionaries.identifiers.ends_with(&expected));
    sender
        .send(Message::Binary(
            ClientMessage::Window(WindowMessage {
                sub_id: 1,
                request_id: 43,
                window: ViewWindow {
                    cursor: vec![],
                    count: 1,
                },
            })
            .encode()
            .unwrap()
            .into(),
        ))
        .await
        .unwrap();
    let ServerMessage::Frame(refresh) = receive(&mut sender).await else {
        panic!("Expected window refresh")
    };
    assert!(refresh.dictionaries.identifiers.ends_with(&expected));
    let (mut peer, initial) = socket::subscription(
        socket::authenticate(addr, 1, 2).await,
        installed::id(1).to_vec(),
        child_id.as_bytes().to_vec(),
        false,
        fixture::VIEW.0,
    )
    .await;
    assert!(matches!(
        call(&mut sender, parent, 10, Id::from_bytes([10; 32])).await,
        Outcome::Refused { .. }
    ));
    let receipt = call(&mut sender, parent, 42, child_id).await;
    if kind != Call::Admitted {
        // The same class as for an event that a person sends to the verb.
        let expected = match kind {
            Call::Unproved => ReasonClass::NotFound,
            _ => ReasonClass::Policy,
        };
        assert!(
            matches!(&receipt, Outcome::Refused { reason } if reason.class() == expected),
            "{receipt:?}"
        );
    } else {
        assert!(matches!(receipt, Outcome::Committed { .. }), "{receipt:?}");
        let ServerMessage::Frame(update) = receive(&mut peer).await else {
            panic!("Expected a provider delta")
        };
        assert_eq!(update.deltas.len(), 1);
        assert!(!update.deltas[0].delta.is_empty());
        let (again, after) = socket::subscription(
            socket::authenticate(addr, 1, 2).await,
            installed::id(1).to_vec(),
            child_id.as_bytes().to_vec(),
            false,
            fixture::VIEW.0,
        )
        .await;
        assert_ne!(initial.rows, after.rows);
        drop(again);
    }
    drop((sender, peer));
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    let store = Store::open(&db).unwrap();
    let mut ids = std::collections::BTreeSet::new();
    for (i, plan) in plans.into_iter().enumerate() {
        let rows = store
            .reader()
            .unwrap()
            .read(|s| {
                s.scan_relation(RelationKey {
                    lineage: plan.header.lineage,
                    relation: REL,
                })
            })
            .unwrap();
        assert_eq!(rows.len(), if kind == Call::Admitted { i + 1 } else { 0 });
        for row in rows {
            assert!(ids.insert(row.id));
            assert_eq!(row.fields[&0], Stored::Int(if i == 0 { 7 } else { 23 }));
        }
    }
}
