#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use std::{collections::BTreeMap, path::Path};

use commonfabric_core_ir::plan::{
    self, AtomParameter, EvidenceBinding, ExecutablePlan, FieldDef, FieldId, FieldType, Header,
    IntegrityExpr, LineageId, PolicyAtom, PolicyDef, PolicyId, ProfileHash, RefKind, RelationDef,
    RelationId, RelationSource, RowKind, Scope, StorageClass, Text, TypeDef, TypeId, atom_kind,
};
use commonfabric_core_kernel::{
    Atom, Clearance, DeclaredPolicy, DerivedIntegrity, ExchangeUnit, ExternalIngest, FactoredLabel,
    FlowVerdict, IngestKind, IntegrityAtom, IntegrityDerivation, IntegrityPattern, Label,
    LabelDictionary, LabelExpr, PinnedSource, RuntimeEnvironment, can_write, check_flows,
    make_principal,
};
use commonfabric_core_store::{
    LabelClassId, LabelClasses,
    binding::{Row, RowLabels, Store},
    labels::{ConsumedClaim, Error, Exchange, Grant, LabelStore},
    schema::{Index, RelationKey, Value},
};
use rusqlite::{Connection, params};

const LINEAGE: LineageId = LineageId([3; 32]);
const RELATION: RelationKey = RelationKey {
    lineage: LINEAGE,
    relation: RelationId(1),
};
const RESOURCE: [u8; 32] = [50; 32];

fn relation_plan() -> ExecutablePlan {
    let field_type = FieldType {
        ty: TypeId(1),
        optional: true,
        requires_integrity: None,
    };
    ExecutablePlan {
        header: Header {
            format_version: 1,
            language_version: 1,
            execution_profile: ProfileHash([0; 32]),
            lineage: LINEAGE,
        },
        types: vec![
            TypeDef::Row {
                fields: BTreeMap::from([(FieldId(10), field_type.clone())]),
            },
            TypeDef::Reference {
                kind: RefKind::RowRef {
                    row_type: TypeId(0),
                },
            },
        ],
        relations: BTreeMap::from([(
            RELATION.relation,
            RelationDef {
                row_type: TypeId(0),
                kind: RowKind::Record,
                scope: Scope::PerSpace,
                fields: BTreeMap::from([(
                    FieldId(10),
                    FieldDef {
                        ty: field_type,
                        nested_path: None,
                        storage: StorageClass::Column,
                        default: None,
                        floor: None,
                        write_ceiling: None,
                    },
                )]),
                owner_column: None,
                policies: Default::default(),
                allow_skip: false,
                indexes: BTreeMap::new(),
                source: RelationSource::Stored,
            },
        )]),
        inputs: BTreeMap::new(),
        queries: BTreeMap::new(),
        views: BTreeMap::new(),
        constants: Vec::new(),
        functions: Vec::new(),
        handlers: BTreeMap::new(),
        rules: BTreeMap::new(),
        effects: BTreeMap::new(),
        templates: BTreeMap::new(),
        sub_plans: BTreeMap::new(),
        policies: BTreeMap::new(),
        labels: BTreeMap::new(),
        interface: Default::default(),
    }
}

fn row(number: u8, labels: RowLabels) -> Row {
    Row {
        id: [number; 32],
        partition: 0,
        owner: [42; 32],
        issuer: None,
        labels,
        expiry: None,
        version: 0,
        occurrence: None,
        fields: BTreeMap::from([(10, Value::Ref(RESOURCE))]),
        field_labels: BTreeMap::from([(10, labels.derived)]),
        reference_labels: BTreeMap::new(),
        visibility: BTreeMap::from([
            (Index::Owner, labels.existence),
            (Index::Inverse(10), labels.existence),
        ]),
    }
}

fn user(name: &str) -> Atom {
    Atom::User(name.into())
}

fn private(name: &str) -> Label {
    Label {
        confidentiality: vec![vec![user(name)]],
        integrity: Vec::new(),
    }
}

fn authored(name: &str) -> IntegrityAtom {
    IntegrityAtom::AuthoredBy {
        sender: name.into(),
        message_id: Some("message-1".into()),
    }
}

fn certified() -> IntegrityAtom {
    IntegrityAtom::PolicyCertified {
        policy_id: "approved".into(),
        enforcer: Some(user("owner")),
    }
}

fn policy(owner: Option<&str>) -> PolicyDef {
    let clauses = owner
        .map(|name| plan::PolicyClause {
            alternatives: [PolicyAtom {
                kind: atom_kind::USER,
                parameters: vec![AtomParameter::Principal {
                    value: Text::from(name),
                }],
                guards: BTreeMap::new(),
                evidence: BTreeMap::new(),
            }]
            .into(),
        })
        .into_iter()
        .collect();
    PolicyDef {
        confidentiality: plan::Confidentiality { clauses },
        integrity: IntegrityExpr::None,
        authorship: None,
        represented_principal: None,
        authorized_writers: None,
    }
}

fn guarded_policy() -> PolicyDef {
    let mut declaration = policy(Some("owner"));
    let actor = PolicyAtom {
        kind: atom_kind::USER,
        parameters: vec![AtomParameter::Principal {
            value: Text::from("owner"),
        }],
        guards: BTreeMap::from([(9, AtomParameter::Bool { value: true })]),
        evidence: BTreeMap::from([(
            4,
            EvidenceBinding {
                evidence_kind: 10,
                bindings: BTreeMap::from([(5, AtomParameter::Digest { bytes: RESOURCE })]),
            },
        )]),
    };
    declaration.authorship = Some(actor.clone());
    declaration.integrity = IntegrityExpr::Atom { atom: actor };
    declaration
}

fn grant(id: u8, kind: &str, viewer: &str, deadline: Option<u64>) -> Grant {
    Grant {
        id: [id; 32],
        kind: kind.into(),
        resource: RESOURCE,
        grantee: user(viewer),
        deadline,
    }
}

fn factored(label: Label, exchange: &Exchange) -> FactoredLabel {
    FactoredLabel::new(
        label,
        vec![
            ExchangeUnit::new(
                exchange.default_ceiling.clone(),
                exchange.lower_ceiling.clone(),
                exchange.release_condition.clone(),
            )
            .unwrap(),
        ],
    )
    .unwrap()
}

fn assert_kernel_ids(labels: &LabelStore, ids: &[LabelClassId]) {
    let foreign = LabelDictionary::new();
    assert_eq!(labels.class_id(foreign.public().class_id()), None);
    for &class_id in ids {
        let id = labels.resolve(class_id).unwrap();
        assert_eq!(labels.class_id(id), Some(class_id));
        assert!(labels.dictionary().get(id).is_ok());
        assert!(foreign.get(id).is_err());
    }
}

#[test]
fn t_label_3_reopens_exact_atoms_clauses_and_row_label_components() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("rich-labels");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let first_atoms = vec![
        user("ada"),
        Atom::Service("moderator".into()),
        Atom::DisplayableToUser("beatrice".into()),
    ];
    let runtimes = vec![
        Atom::Runtime {
            environment: RuntimeEnvironment::Local {
                device_id: "phone".into(),
                platform: Some("ios".into()),
                app_id: None,
                attestation: Some("device-attestation".into()),
            },
        },
        Atom::Runtime {
            environment: RuntimeEnvironment::Confidential {
                tee: "tee".into(),
                provider: "provider".into(),
                image_hash: "image".into(),
                attestation: "tee-attestation".into(),
            },
        },
        Atom::Runtime {
            environment: RuntimeEnvironment::Server {
                operator: "operator".into(),
                image_hash: Some("server-image".into()),
                attestation: None,
            },
        },
    ];
    let rich = Label {
        confidentiality: vec![first_atoms.clone(), runtimes.clone()],
        integrity: vec![
            certified(),
            IntegrityAtom::PolicyCertified {
                policy_id: "independent".into(),
                enforcer: None,
            },
            authored("ada"),
            IntegrityAtom::AuthoredBy {
                sender: "beatrice".into(),
                message_id: None,
            },
            IntegrityAtom::ExternalIngest(ExternalIngest::Channel {
                channel: "feed".into(),
                audience: "ada".into(),
                received_at: "t1".into(),
                value_digest: "channel-digest".into(),
            }),
            IntegrityAtom::ExternalIngest(ExternalIngest::Fetch {
                kind: IngestKind::Fetch,
                pinned_source: PinnedSource {
                    url: "https://example.com/news".into(),
                    commit_sha: "revision".into(),
                },
                received_at: "t2".into(),
                value_digest: "fetch-digest".into(),
            }),
            IntegrityAtom::RuntimeImage {
                image_hash: "image".into(),
            },
        ],
    };
    let ttl = Label {
        confidentiality: vec![vec![Atom::Ttl(90)]],
        integrity: Vec::new(),
    };
    let mut timed = private("ada");
    timed.confidentiality.push(vec![Atom::Expires(55)]);
    let exchange = Exchange {
        default_ceiling: vec![vec![user("owner")]],
        lower_ceiling: vec![vec![user("ada")]],
        release_condition: vec![vec![Atom::Service("moderator".into())]],
    };
    let timed_exchange = |deadline| {
        let mut exchange = exchange.clone();
        exchange
            .release_condition
            .push(vec![Atom::Expires(deadline)]);
        exchange
    };
    let mut labels = LabelStore::open(&store).unwrap();
    let ids = labels
        .write(&mut store, |tx| {
            let rich_class = tx.intern_class(rich.clone())?;
            let mut reordered = rich.clone();
            reordered.confidentiality.reverse();
            reordered.confidentiality[0].reverse();
            reordered.integrity.reverse();
            assert_eq!(tx.intern_class(reordered)?, rich_class);
            let ttl_class = tx.intern_class(ttl.clone())?;
            let timed_class = tx.intern_factored_class(timed.clone(), vec![timed_exchange(55)])?;
            let mut later = private("ada");
            later.confidentiality.push(vec![Atom::Expires(60)]);
            assert_eq!(
                tx.intern_factored_class(later, vec![timed_exchange(60)])?,
                timed_class
            );
            let link =
                tx.intern_factored_class(rich.clone(), vec![exchange.clone(), exchange.clone()])?;
            let mut row = row(
                1,
                RowLabels {
                    declared: 0,
                    derived: rich_class,
                    integrity: rich_class,
                    existence: timed_class,
                    link,
                },
            );
            row.expiry = Some(55);
            tx.writer().upsert(RELATION, &row)?;
            Ok([0, rich_class, ttl_class, timed_class, link])
        })
        .unwrap();
    let expected = [
        FactoredLabel::default(),
        FactoredLabel::try_from(rich.clone()).unwrap(),
        FactoredLabel::try_from(ttl).unwrap(),
        factored(
            Label {
                confidentiality: vec![vec![user("ada")], vec![Atom::Expires(0)]],
                integrity: Vec::new(),
            },
            &timed_exchange(0),
        ),
        factored(rich, &exchange),
    ];
    let mut decision_facts = vec![vec![], vec![user("owner"), runtimes[0].clone()]];
    decision_facts.push(vec![
        first_atoms[0].clone(),
        runtimes[0].clone(),
        first_atoms[1].clone(),
    ]);
    let verdicts = |labels: &mut LabelStore, deadline| {
        assert_kernel_ids(labels, &ids);
        for (&id, expected) in ids.iter().zip(&expected) {
            assert_eq!(labels.class_shape(id), Some(expected));
        }
        let timed = factored(timed.clone(), &timed_exchange(deadline));
        assert!(labels.label(ids[3]).is_none());
        assert!(
            labels
                .bind_timed_label(ids[3], FactoredLabel::default())
                .is_err()
        );
        let bound = labels.bind_expiry(ids[3], deadline).unwrap();
        assert_eq!(labels.dictionary().resolve(&bound), Ok(&timed));
        for (now, allowed) in [(55, true), (56, false)] {
            let principal = make_principal(now, &decision_facts[2]);
            let clearance = Clearance::new(&principal, &[], labels.position());
            assert_eq!(
                clearance.allows(labels.dictionary().resolve(&bound).unwrap()),
                allowed
            );
        }
        let mut checker = LabelDictionary::new();
        let handles: Vec<_> = ids
            .iter()
            .map(|&id| {
                let label = if id == ids[3] {
                    labels.dictionary().resolve(&bound).unwrap()
                } else {
                    labels
                        .dictionary()
                        .resolve(labels.label(id).unwrap())
                        .unwrap()
                };
                checker.intern(label.clone()).unwrap()
            })
            .collect();
        let mut output = Vec::new();
        for source in &handles {
            for destination in &handles {
                output.push(checker.can_write_ids(source, destination).unwrap());
                let joined = checker.join_ids(source, destination).unwrap();
                assert!(checker.can_write_ids(source, &joined).unwrap());
                for (now, facts) in [54, 56]
                    .into_iter()
                    .flat_map(|now| decision_facts.iter().map(move |facts| (now, facts)))
                {
                    let clearance =
                        Clearance::new(&make_principal(now, facts), &[], Default::default());
                    output.push(checker.can_access_id(&clearance, &joined).unwrap());
                }
            }
        }
        output
    };
    let before = verdicts(&mut labels, 55);
    let old_id = labels.resolve(ids[1]).unwrap();
    drop(labels);
    drop(store);

    let store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    assert_eq!(labels.class_id(old_id), None);
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let row = snapshot.get(RELATION, &[1; 32])?.unwrap();
            assert_eq!(
                row.labels,
                RowLabels {
                    declared: ids[0],
                    derived: ids[1],
                    integrity: ids[1],
                    existence: ids[3],
                    link: ids[4],
                }
            );
            assert_eq!(row.field_labels[&10], ids[1]);
            assert_eq!(verdicts(&mut labels, row.expiry.unwrap() as u64), before);
            Ok(())
        })
        .unwrap();
}

/// Lowers the fixture's single user-atom declarations to kernel inputs.
fn fixture_declaration(policy: &PolicyDef) -> Label {
    Label {
        confidentiality: policy
            .confidentiality
            .clauses
            .iter()
            .map(|clause| {
                clause
                    .alternatives
                    .iter()
                    .map(|atom| {
                        assert_eq!(atom.kind, atom_kind::USER);
                        assert!(atom.guards.is_empty() && atom.evidence.is_empty());
                        let [AtomParameter::Principal { value }] = &atom.parameters[..] else {
                            panic!("fixture must declare a user")
                        };
                        user(std::str::from_utf8(value.index_key()).unwrap())
                    })
                    .collect()
            })
            .collect(),
        integrity: Vec::new(),
    }
}

#[derive(Debug, Eq, PartialEq)]
struct Decisions {
    flows: Vec<FlowVerdict>,
    clearance: Vec<(bool, bool)>,
}

fn decision_matrix(
    labels: &LabelStore,
    classes: [LabelClassId; 3],
    claim: &ConsumedClaim,
) -> Decisions {
    let declarations: Vec<_> = [PolicyId(0), PolicyId(1)]
        .map(|id| fixture_declaration(&labels.policies()[&id]))
        .into();
    assert!(matches!(
        labels.policies()[&PolicyId(2)].integrity,
        IntegrityExpr::Atom { .. }
    ));
    let policies = declarations
        .iter()
        .map(DeclaredPolicy::ConfidentialityOnly)
        .chain([DeclaredPolicy::Runtime])
        .collect::<Vec<_>>();
    let expressions = [
        LabelExpr::Declared(0),
        LabelExpr::Declared(1),
        LabelExpr::Declared(2),
    ];
    let flows = check_flows(
        &policies,
        &expressions
            .iter()
            .flat_map(|source| expressions.iter().map(move |target| (source, target)))
            .collect::<Vec<_>>(),
    )
    .unwrap();
    let floor = [IntegrityPattern::PolicyCertified {
        policy_id: Some("approved".into()),
        enforcer: Some(user("owner")),
    }];
    let mut clearance = Vec::new();
    for time in [19, 20, 21, 99] {
        for viewer in ["owner", "alice", "bob", "charlie", "outside"] {
            let facts = [user(viewer)];
            let principal = make_principal(time, &facts);
            // The fixture supplies the exchange inputs an external verifier
            // derives from the admitted records for this exact resource.
            let grant_for = |id: u8, kind| {
                labels.grant(&[id; 32]).is_some_and(|grant| {
                    grant.kind == kind
                        && grant.resource == RESOURCE
                        && grant.grantee == facts[0]
                        && grant.deadline.is_none_or(|deadline| time <= deadline)
                })
            };
            let released = grant_for(1, "release")
                || grant_for(2, "release")
                || (grant_for(3, "release") && !labels.is_consumed(claim));
            let endorsed = grant_for(4, "endorse");
            let access = Clearance::new(&principal, &[], labels.position());
            let mut integrity = Clearance::new(&principal, &floor, labels.position());
            if endorsed {
                integrity = integrity.with_trust_closure(
                    [IntegrityDerivation {
                        witness: authored("owner"),
                        conclusion: DerivedIntegrity::Atom(certified()),
                    }]
                    .into(),
                );
            }
            for class in classes {
                let stored = labels
                    .dictionary()
                    .resolve(labels.label(class).unwrap())
                    .unwrap();
                let ceiling = Exchange {
                    default_ceiling: stored.confidentiality().to_vec(),
                    lower_ceiling: vec![vec![facts[0].clone()]],
                    release_condition: if released { vec![] } else { vec![vec![]] },
                };
                let label = factored(
                    Label {
                        confidentiality: vec![],
                        integrity: stored.integrity().to_vec(),
                    },
                    &ceiling,
                );
                clearance.push((access.allows(&label), integrity.allows(&label)));
            }
        }
    }
    Decisions { flows, clearance }
}

#[test]
fn t_store_11_replays_flow_release_and_endorsement_inputs() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("policy-plane");
    let mut store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let claims_id = [90; 32];
    let active = grant(1, "release", "alice", Some(20));
    let classes = labels
        .write(&mut store, |tx| {
            let owner = private("owner");
            let multi = Label {
                confidentiality: vec![
                    vec![user("owner"), user("charlie")],
                    vec![user("owner"), user("bob")],
                ],
                integrity: vec![authored("owner")],
            };
            let classes = [
                tx.intern_class(Label::default())?,
                tx.intern_class(owner)?,
                tx.intern_class(multi)?,
            ];
            tx.record_policy(PolicyId(0), policy(None))?;
            tx.record_policy(PolicyId(1), policy(Some("initial")))?;
            tx.record_policy(PolicyId(1), policy(Some("owner")))?;
            tx.record_policy(PolicyId(2), guarded_policy())?;
            tx.record_grant(active.clone())?;
            tx.record_grant(grant(2, "release", "bob", None))?;
            tx.record_grant(grant(3, "release", "charlie", None))?;
            tx.record_grant(grant(4, "endorse", "alice", Some(20)))?;
            Ok(classes)
        })
        .unwrap();
    let claim = ConsumedClaim {
        class: classes[2],
        id: claims_id,
    };
    let before_revocation = decision_matrix(&labels, classes, &claim);
    labels
        .write(&mut store, |tx| {
            tx.record_revocation([2; 32])?;
            tx.record_consumed_claim(claim)?;
            Ok(())
        })
        .unwrap();
    let before = decision_matrix(&labels, classes, &claim);
    assert_ne!(before, before_revocation);
    assert_eq!(
        before.flows,
        [
            FlowVerdict::Allowed,
            FlowVerdict::Allowed,
            FlowVerdict::NotStatic,
            FlowVerdict::Refused,
            FlowVerdict::Allowed,
            FlowVerdict::NotStatic,
            FlowVerdict::NotStatic,
            FlowVerdict::NotStatic,
            FlowVerdict::NotStatic,
        ]
    );
    // At the deadline Alice can release and endorse. On the next tick both
    // grants expire. Bob and Charlie lose their releases in the second batch.
    assert_eq!(before.clearance[20], (true, true));
    assert_eq!(before.clearance[35], (false, false));
    for i in [8, 11] {
        assert_eq!(before_revocation.clearance[i], (true, false));
        assert_eq!(before.clearance[i], (false, false));
    }
    let position = labels.position();
    assert_eq!((position.policy, position.grants), (4, 6));
    let declarations = labels.policies().clone();
    drop(labels);
    drop(store);

    let store = Store::open(&path).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    assert_eq!(labels.position(), position);
    assert_eq!(labels.policies(), &declarations);
    assert_eq!(labels.grant(&active.id), Some(&active));
    assert!(labels.grant(&[2; 32]).is_none());
    assert!(labels.is_consumed(&claim));
    assert!(!labels.is_consumed(&ConsumedClaim {
        class: classes[1],
        ..claim
    }));
    assert_eq!(decision_matrix(&labels, classes, &claim), before);
}

#[test]
fn store_12_commits_metadata_and_the_first_row_with_one_sync_and_rolls_back_both() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("atomic");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let declared = policy(Some("owner"));
    let active = grant(1, "release", "alice", Some(30));
    store.take_work();
    let class = labels
        .write(&mut store, |tx| {
            let class = tx.intern_class(private("owner"))?;
            tx.record_policy(PolicyId(0), declared.clone())?;
            tx.record_grant(active.clone())?;
            tx.writer().upsert(
                RELATION,
                &row(
                    1,
                    RowLabels {
                        existence: class,
                        ..Default::default()
                    },
                ),
            )?;
            Ok(class)
        })
        .unwrap();
    let work = store.take_work();
    assert_eq!((work.transactions, work.syncs), (1, 1), "{work:?}");
    let committed = labels.position();
    let mut rolled_back = None;
    let error = labels
        .write(&mut store, |tx| {
            let class = tx.intern_class(private("rolled-back"))?;
            rolled_back = Some(class);
            tx.record_policy(PolicyId(0), policy(Some("rolled-back")))?;
            tx.record_grant(grant(2, "release", "rolled-back", None))?;
            tx.record_revocation(active.id)?;
            tx.record_consumed_claim(ConsumedClaim {
                class,
                id: [30; 32],
            })?;
            tx.writer().upsert(
                RELATION,
                &row(
                    2,
                    RowLabels {
                        existence: class,
                        ..Default::default()
                    },
                ),
            )?;
            Err::<(), _>(Error::Write("abort the batch"))
        })
        .unwrap_err();
    assert!(matches!(error, Error::Write("abort the batch")));
    let rolled_back = rolled_back.unwrap();
    let verify = |labels: &LabelStore| {
        assert_eq!(labels.position(), committed);
        assert_eq!(labels.policies()[&PolicyId(0)], declared);
        assert_eq!(labels.grant(&active.id), Some(&active));
        assert!(labels.grant(&[2; 32]).is_none());
        assert!(!labels.is_consumed(&ConsumedClaim {
            class: rolled_back,
            id: [30; 32]
        }));
        assert!(labels.resolve(rolled_back).is_none());
    };
    verify(&labels);
    drop(labels);
    drop(store);

    let store = Store::open(&path).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    verify(&labels);
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let labels = LabelStore::load(snapshot).unwrap();
            assert!(snapshot.get(RELATION, &[2; 32])?.is_none());
            let saved = snapshot.get(RELATION, &[1; 32])?.unwrap();
            assert_eq!(saved.labels.existence, class);
            let handle = labels.label(saved.labels.existence).unwrap();
            let shape = labels.dictionary().resolve(handle).unwrap();
            let owner = [user("owner")];
            let clearance = Clearance::new(&make_principal(15, &owner), &[], labels.position());
            assert!(clearance.allows(shape));
            let source = fixture_declaration(&labels.policies()[&PolicyId(0)]);
            assert!(can_write(
                &source,
                &Label {
                    confidentiality: shape.confidentiality().to_vec(),
                    integrity: shape.integrity().to_vec()
                }
            ));
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_duplicate_claim_aborts_the_batch_even_when_its_error_is_handled() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("claims")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let claim = ConsumedClaim {
        class: 0,
        id: [8; 32],
    };
    labels
        .write(&mut store, |tx| tx.record_consumed_claim(claim))
        .unwrap();
    let position = labels.position();
    let error = labels
        .write(&mut store, |tx| {
            tx.record_policy(PolicyId(0), policy(None))?;
            let error = tx.record_consumed_claim(claim).unwrap_err();
            assert!(matches!(
                error,
                Error::Write("claim already consumed in this class")
            ));
            Ok(())
        })
        .unwrap_err();
    assert!(matches!(
        error,
        Error::Binding(commonfabric_core_store::binding::Error::WritePoisoned)
    ));
    assert_eq!(labels.position(), position);
    assert!(labels.policies().is_empty());
    let labels = LabelStore::open(&store).unwrap();
    assert!(labels.is_consumed(&claim));
    assert!(labels.policies().is_empty());
}

#[test]
fn store_12_discards_the_delta_when_sqlite_rejects_the_commit() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("failed-commit");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let mut oversized = grant(1, "release", "alice", Some(20));
    oversized.kind = "x".repeat(3 * 1024 * 1024);
    let mut staged = None;
    let error = labels
        .write(&mut store, |tx| {
            let class = tx.intern_class(private("owner"))?;
            tx.record_policy(PolicyId(0), policy(Some("owner")))?;
            tx.record_grant(oversized)?;
            tx.writer().upsert(
                RELATION,
                &row(
                    1,
                    RowLabels {
                        existence: class,
                        ..Default::default()
                    },
                ),
            )?;
            staged = Some(class);
            Ok(())
        })
        .unwrap_err();
    let class = staged.expect("the callback completed before the commit failed");
    assert!(matches!(
        error,
        Error::Binding(commonfabric_core_store::binding::Error::WalBudgetExceeded)
    ));
    let absent = |labels: &LabelStore| {
        assert!(labels.resolve(class).is_none());
        assert!(labels.policies().is_empty());
        assert!(labels.grant(&[1; 32]).is_none());
    };
    absent(&labels);
    drop(labels);
    drop(store);
    let store = Store::open(&path).unwrap();
    absent(&LabelStore::open(&store).unwrap());
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            assert!(snapshot.get(RELATION, &[1; 32])?.is_none());
            Ok(())
        })
        .unwrap();
}

fn seed_metadata(path: &Path) {
    let mut store = Store::open(path).unwrap();
    LabelStore::open(&store)
        .unwrap()
        .write(&mut store, |tx| {
            tx.intern_class(private("owner"))?;
            tx.record_policy(PolicyId(0), policy(Some("owner")))?;
            tx.record_grant(grant(1, "release", "alice", Some(30)))
        })
        .unwrap();
}

#[test]
fn store_11_reports_the_table_check_and_offset_of_corrupt_records() {
    let directory = tempfile::tempdir().unwrap();
    // The class contains one clause with one atom, followed by empty
    // integrity and exchange lists. The first atom ID starts at byte 9.
    let dangling = [
        1, 1, 0, 0, 0, 1, 0, 0, 0, 99, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let duplicate_clause = [
        1, 2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0,
    ];
    let cases = [
        (
            "label_atoms",
            "atom",
            0,
            &[1, 0][..],
            "truncated payload",
            2,
        ),
        ("label_atoms", "atom", 0, &[1, 42], "unknown atom tag", 1),
        ("label_dict", "class", 1, &[1], "truncated record", 1),
        ("label_dict", "class", 1, &dangling, "dangling atom ID", 9),
        (
            "label_dict",
            "class",
            2,
            &duplicate_clause,
            "noncanonical class encoding",
            1,
        ),
        ("policies", "policy", 1, b"CRPL\x01", "policy frame", 5),
        (
            "grants",
            "record",
            1,
            &[1, 42],
            "unknown grant record tag",
            1,
        ),
    ];
    for (case, &(table, column, id, bytes, check, offset)) in cases.iter().enumerate() {
        let path = directory.path().join(case.to_string());
        seed_metadata(&path);
        let sqlite = Connection::open(&path).unwrap();
        let sql = if table == "label_dict" && id == 2 {
            // A distinct blob at a second ID encodes the same canonical class.
            "INSERT INTO label_dict (class, id) VALUES (?, ?)".into()
        } else {
            format!("UPDATE {table} SET {column} = ? WHERE id = ?")
        };
        assert_eq!(sqlite.execute(&sql, params![bytes, id]).unwrap(), 1);
        drop(sqlite);

        let store = Store::open(&path).unwrap();
        let Err(Error::Decode(error)) = LabelStore::open(&store) else {
            panic!("{table} must fail closed")
        };
        assert_eq!(
            (error.table, error.id, error.check, error.offset),
            (table, id, check, offset)
        );
        assert!(error.to_string().starts_with(&format!(
            "`{table}` record {id} failed {check} at byte {offset}"
        )));
    }
}

#[test]
fn a_stale_or_cross_space_view_cannot_write_label_metadata() {
    let directory = tempfile::tempdir().unwrap();
    let mut a = Store::open(directory.path().join("a")).unwrap();
    let mut b = Store::open(directory.path().join("b")).unwrap();
    let mut labels = LabelStore::open(&a).unwrap();
    let mut stale = LabelStore::open(&a).unwrap();
    assert!(
        labels
            .write::<()>(&mut b, |_| panic!("foreign writer called"))
            .is_err()
    );
    labels
        .write(&mut a, |tx| tx.intern_class(private("owner")))
        .unwrap();
    assert!(
        stale
            .write::<()>(&mut a, |_| panic!("stale writer called"))
            .is_err()
    );
}
