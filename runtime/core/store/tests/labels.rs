#![cfg(all(feature = "server", not(target_arch = "wasm32")))]
#![forbid(unsafe_code)]

use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    path::Path,
    process::{Command, Stdio},
};

use commonfabric_core_ir::plan::{
    self, AtomParameter, EvidenceBinding, ExecutablePlan, FieldDef, FieldId, FieldType, Header,
    IntegrityExpr, LineageId, PolicyAtom, PolicyDef, PolicyId, ProfileHash, RefKind, RelationDef,
    RelationId, RelationSource, RowKind, Scope, StorageClass, Text, TypeDef, TypeId, atom_kind,
};
use commonfabric_core_kernel::{
    Atom, Clearance, CommandCapture, DeclaredPolicy, DerivedIntegrity, ExchangeUnit,
    ExternalIngest, FactoredLabel, FlowVerdict, IngestKind, IntegrityAtom, IntegrityDerivation,
    IntegrityPattern, Label, LabelDictionary, LabelExpr, PinnedSource, RuntimeEnvironment,
    can_write, check_flows, make_principal,
};
use commonfabric_core_store::{
    LabelClassId, LabelClasses,
    binding::{Reader, ReferenceLabels, Row, RowLabels, Store},
    labels::{ConsumedClaim, Error, Exchange, Grant, LabelPosition, LabelStore},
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
        deadline: deadline.map(commonfabric_core_store::TimestampSecs),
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
            row.expiry = Some(commonfabric_core_store::TimestampSecs(55));
            tx.upsert_row(RELATION, &row)?;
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
            let clearance = Clearance::new(&principal, &[], labels.position(), None);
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
                        Clearance::new(&make_principal(now, facts), &[], Default::default(), None);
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
            assert_eq!(verdicts(&mut labels, row.expiry.unwrap().0 as u64), before);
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
        .map(|id| fixture_declaration(&labels.policies()[&(LINEAGE, id)]))
        .into();
    assert!(matches!(
        labels.policies()[&(LINEAGE, PolicyId(2))].integrity,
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
                        && grant.deadline.is_none_or(|deadline| time <= deadline.0)
                })
            };
            let released = grant_for(1, "release")
                || grant_for(2, "release")
                || (grant_for(3, "release") && !labels.is_consumed(claim));
            let endorsed = grant_for(4, "endorse");
            let access = Clearance::new(&principal, &[], labels.position(), None);
            let mut integrity = Clearance::new(&principal, &floor, labels.position(), None);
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
            tx.record_policy((LINEAGE, PolicyId(0)), policy(None))?;
            tx.record_policy((LINEAGE, PolicyId(1)), policy(None))?;
            tx.record_policy((LINEAGE, PolicyId(1)), policy(Some("owner")))?;
            tx.record_policy((LINEAGE, PolicyId(2)), guarded_policy())?;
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
    assert_eq!(labels.grant_revision(), (4, 0));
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
    assert_eq!(labels.grant_revision(), (3, 1));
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
    assert_eq!(labels.grant_revision(), (3, 1));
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
fn a_value_read_through_a_link_keeps_its_author_and_both_limits_on_readers() {
    use commonfabric_core_kernel::{Access, Check, Recipient};

    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("linked")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let written = |writer: &str| Label {
        confidentiality: vec![vec![user("alice"), user(writer)]],
        integrity: vec![authored(writer)],
    };
    let (value, link) = labels
        .write(&mut store, |tx| {
            Ok((
                tx.intern_class(written("ben"))?,
                tx.intern_class(written("cara"))?,
            ))
        })
        .unwrap();
    let value = labels.label(value).unwrap().clone();
    let link = labels.label(link).unwrap().clone();
    let read = labels.passed_on(&value, &link).unwrap();
    let label = labels.dictionary().resolve(&read).unwrap();
    assert_eq!(label.integrity(), &[authored("ben")]);

    let position = labels.position();
    let person =
        |name: &str, limit| Clearance::new(&make_principal(0, &[user(name)]), &[], position, limit);
    assert_eq!(
        labels.may_send(&person("alice", None), &read, Recipient::Service),
        Ok(Access::Allowed)
    );
    let limit = vec![vec![user("ben")]];
    for asking in [
        person("ben", None),
        person("cara", None),
        person("alice", Some(&limit)),
    ] {
        assert!(matches!(
            labels.may_send(&asking, &read, Recipient::Service),
            Ok(Access::Refused(denied)) if denied.check() == Check::Readers
        ));
    }
}

#[test]
fn redirecting_a_link_preserves_the_supplier_of_an_already_bound_reference() {
    use commonfabric_core_ir::{identity::Id, plan::InputId};
    use commonfabric_core_store::instances::{
        Binding, Column, Link, Mark, PatternReference, Source,
    };

    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("redirect");
    let mut store = Store::open(&path).unwrap();
    store.prepare_instances().unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let supplier = |name| Label {
        integrity: vec![authored(name)],
        ..Label::default()
    };
    let (readers, alice, ben) = labels
        .write(&mut store, |tx| {
            Ok((
                tx.intern_class(private("reader"))?,
                tx.intern_class(supplier("alice"))?,
                tx.intern_class(supplier("ben"))?,
            ))
        })
        .unwrap();
    let column = Column {
        relation: RELATION,
        field: FieldId(10),
    };
    let owner = Id::from_bytes([1; 32]);
    let link = Link {
        instance: [42; 32],
        relation: RELATION.relation.0,
        row: RESOURCE,
        field: column.field.0,
        label: readers,
        supplier: alice,
        writable: false,
    };
    let redirected = Link {
        supplier: ben,
        ..link.clone()
    };
    let hash = store.active_plan(LINEAGE).unwrap().unwrap();
    let bound = |link: &Link| PatternReference {
        home: [4; 32],
        hash: hash.0,
        lineage: LINEAGE.0,
        inputs: BTreeMap::from([(
            1,
            Binding {
                source: Source::Reference(link.clone()),
                fields: BTreeMap::new(),
                allow_skip: false,
            },
        )]),
    };
    let first = bound(&link);
    let second = bound(&redirected);
    assert_ne!(first.digest().unwrap(), second.digest().unwrap());
    let (a, b) = store
        .write(|writer| {
            writer.upsert(RELATION, &row(1, RowLabels::default()))?;
            assert!(!writer.registered_pattern(LINEAGE)?);
            writer.advance_pattern(LINEAGE, None, hash)?;
            assert!(writer.registered_pattern(LINEAGE)?);
            assert_eq!(writer.redirect(column, owner, Some(&link))?, Mark::First);
            let a = writer.intern_pattern(&first)?;
            assert_eq!(
                writer.redirect(column, owner, Some(&redirected))?,
                Mark::Unchanged
            );
            let b = writer.intern_pattern(&second)?;
            assert_ne!(a, b);
            assert_eq!(writer.intern_pattern(&first)?, a);
            assert_eq!(writer.pattern_reference(a)?.as_ref(), Some(&first));
            assert_eq!(writer.bound_inputs(LINEAGE)?, [InputId(1)].into());
            Ok((a, b))
        })
        .unwrap();
    drop(store);

    let mut store = Store::open(&path).unwrap();
    let mut reader = store.reader().unwrap();
    reader
        .read(|snapshot| {
            assert!(snapshot.marked(column)?);
            assert_eq!(
                snapshot.overrides(column, &[owner])?,
                BTreeMap::from([(owner, redirected)])
            );
            assert_eq!(snapshot.current_pattern(&first)?, hash);
            assert_eq!(snapshot.pattern_reference(a)?.as_ref(), Some(&first));
            assert_eq!(snapshot.pattern_reference(b)?, Some(second));
            Ok(())
        })
        .unwrap();
    assert_eq!(
        store
            .write(|writer| writer.redirect(column, owner, None))
            .unwrap(),
        Mark::Last
    );
    reader
        .read(|snapshot| {
            assert!(!snapshot.marked(column)?);
            assert!(snapshot.overrides(column, &[owner])?.is_empty());
            assert_eq!(snapshot.pattern_reference(a)?, Some(first));
            Ok(())
        })
        .unwrap();
}

#[test]
fn a_personal_field_keeps_its_writer_and_counts_only_for_its_owner() {
    use commonfabric_core_ir::identity::{Id, SiteId};
    use commonfabric_core_store::{
        events::PrincipalId,
        instances::{Labeled, StateKey},
    };

    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("personal")).unwrap();
    store.prepare_instances().unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let label = labels
        .write(&mut store, |tx| {
            tx.intern_class(Label {
                integrity: vec![authored("alice")],
                ..private("alice")
            })
        })
        .unwrap();
    let person = PrincipalId([7; 32]);
    let other = PrincipalId([8; 32]);
    let site = SiteId([5; 32]);
    let key = StateKey {
        lineage: LINEAGE,
        site,
        partition: &person.0,
    };
    let child = LineageId([9; 32]);
    let parent = row(1, RowLabels::default());
    let owner = Id::from_bytes(parent.id);
    let value = Labeled {
        value: Value::Text(b"by alice".to_vec()),
        label,
    };
    store
        .write(|writer| {
            writer.upsert(RELATION, &parent)?;
            writer.record_part(owner, site, LINEAGE, parent.owner, child)?;
            writer.handle_state(key, owner, &value, |_, _| Ok(value.clone()))
        })
        .unwrap();
    let mut reader = store.reader().unwrap();
    reader
        .read(|snapshot| {
            assert_eq!(snapshot.stored_parts(LINEAGE)?, [child].into());
            assert_eq!(snapshot.state_lineages(&person.0)?, [LINEAGE]);
            let stored = snapshot.owned_state(key, &[owner])?;
            assert_eq!(stored[&owner], value);
            let handle = labels.label(stored[&owner].label).unwrap();
            assert_eq!(
                labels.dictionary().resolve(handle).unwrap().integrity(),
                &[authored("alice")]
            );
            let other_key = StateKey {
                partition: &other.0,
                ..key
            };
            assert!(snapshot.owned_state(other_key, &[owner])?.is_empty());
            let instance = parent.owner;
            let column = |person, writes: &[_], deletes: &[_]| {
                snapshot.personal_column_bytes(
                    RELATION,
                    site,
                    (instance, false),
                    person,
                    writes,
                    deletes,
                )
            };
            let part = |person, writes: &[Labeled], deletes: &[_]| {
                snapshot.personal_part_bytes(
                    LINEAGE,
                    instance,
                    person,
                    writes.iter().map(|v| (site, owner, v)),
                    deletes,
                )
            };
            let charged = |v: &Labeled| 32 + rmp_serde::to_vec(v).unwrap().len() as u64;
            let bytes = charged(&value);
            assert_eq!(column(person, &[], &[])?, bytes);
            assert_eq!(part(person, &[], &[])?, bytes);
            assert_eq!(column(other, &[], &[])?, 0);
            assert_eq!(part(other, &[], &[])?, 0);
            let replacement = Labeled {
                value: Value::Text(b"edited by alice".to_vec()),
                label,
            };
            let expected = charged(&replacement);
            let next = [(LINEAGE, site, owner, replacement.clone())];
            assert_eq!(column(person, &next, &[])?, expected);
            assert_eq!(part(person, &[replacement], &[])?, expected);
            let removed = [(RELATION, parent.id)];
            assert_eq!(column(person, &[], &removed)?, 0);
            assert_eq!(part(person, &[], &removed)?, 0);
            Ok(())
        })
        .unwrap();
    store.write(|writer| writer.remove_owned(owner)).unwrap();
    reader
        .read(|snapshot| {
            assert!(snapshot.stored_parts(LINEAGE)?.is_empty());
            assert!(snapshot.owned_state(key, &[owner])?.is_empty());
            Ok(())
        })
        .unwrap();
}

/// The author of a value does not matter. A class that the table does not have
/// is not public.
#[test]
fn a_class_is_public_if_it_restricts_no_reader() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("public")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let mut private_by = private("alice");
    private_by.integrity.push(authored("alice"));
    let expiring = Label {
        confidentiality: vec![vec![Atom::Expires(20)]],
        ..Default::default()
    };
    let by = Label {
        integrity: vec![authored("alice")],
        ..Default::default()
    };
    let shapes = [Label::default(), by, private("alice"), private_by, expiring];
    let classes = labels
        .write(&mut store, |tx| {
            shapes
                .map(|label| tx.intern_class(label))
                .into_iter()
                .collect()
        })
        .unwrap();
    let public = |id: &LabelClassId| labels.is_public(*id);
    let classes: Vec<LabelClassId> = classes;
    let unknown = classes.iter().max().unwrap() + 1;
    assert_eq!(
        classes.iter().map(public).collect::<Vec<_>>(),
        [true, true, false, false, false]
    );
    assert!(!public(&unknown));
}

/// A directory turn can reuse only the writer's committed classes, policies
/// and grants, even if another snapshot stages the same class number.
#[test]
fn a_writer_dictionary_follows_the_head_of_its_own_store() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("labels")).unwrap();
    let current =
        |store: &Store, labels: &LabelStore| store.read(|s| Ok(labels.current_at(s))).unwrap();
    let mut writer = LabelStore::open(&store).unwrap();
    writer.write(&mut store, |_| Ok(())).unwrap();
    let mut snapshot = store.read(|s| Ok(LabelStore::load(s))).unwrap().unwrap();
    assert!(current(&store, &writer));
    assert!(!current(&store, &snapshot));
    let saved = LabelStore::open(&store).unwrap();
    let staged = snapshot
        .stage_class(&private("reader").try_into().unwrap())
        .unwrap();
    let added = writer
        .write(&mut store, |tx| tx.intern_class(private("owner")))
        .unwrap();
    assert_eq!(staged, added);
    assert!(!current(&store, &snapshot));
    assert!(!current(&store, &saved));
    assert!(current(&store, &writer));
    let mut other = Store::open(dir.path().join("other")).unwrap();
    LabelStore::open(&other)
        .unwrap()
        .write(&mut other, |tx| tx.intern_class(private("owner")))
        .unwrap();
    assert!(!current(&other, &writer));
}

#[test]
fn a_reader_reuses_only_the_durable_dictionary_at_its_sqlite_version() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("dictionary");
    let mut store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let class = labels
        .write(&mut store, |tx| tx.intern_class(private("owner")))
        .unwrap();
    let mut reader = store.reader().unwrap();
    let load = |reader: &mut commonfabric_core_store::binding::Reader| {
        reader.read(|s| Ok(LabelStore::load(s))).unwrap()
    };
    let mut first = load(&mut reader).unwrap();
    let cold = reader.take_work().rows_read;
    let staged = first
        .stage_class(&private("transient").try_into().unwrap())
        .unwrap();
    let again = load(&mut reader).unwrap();
    assert_eq!(again.class_shape(class), labels.class_shape(class));
    assert!(!again.is_public(class));
    assert!(again.class_shape(staged).is_none());
    assert_ne!(first.label(class), again.label(class));
    let warm = reader.take_work();
    assert!(cold > 0);
    assert_eq!(warm.rows_read, 0);
    assert!(warm.read_steps < 30, "{warm:?}");
    store.record_installation(LINEAGE, b"local").unwrap();
    store.take_work();
    reader
        .read(|s| {
            assert!(labels.current_for_event(s, &store));
            Ok(())
        })
        .unwrap();
    let validation = store.take_work();
    assert_eq!(validation.rows_read, 0);
    assert!(validation.read_steps < 30, "{validation:?}");
    reader.take_work();
    assert_eq!(
        load(&mut reader).unwrap().class_shape(class),
        labels.class_shape(class)
    );
    assert_eq!(reader.take_work().rows_read, 0);
    let other = Connection::open(path).unwrap();
    other
        .execute("UPDATE label_dict SET class=x'ff' WHERE id=?", [class])
        .unwrap();
    // The heads still agree. This change has no corresponding local write.
    reader
        .read(|s| {
            assert!(labels.current_at(s));
            Ok(())
        })
        .unwrap();
    assert!(matches!(load(&mut reader), Err(Error::Decode(_))));
}

#[test]
fn an_event_uses_the_dictionary_of_its_own_writer_connection() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("writer");
    for mut store in [
        Store::open_in_memory().unwrap(),
        Store::open(&path).unwrap(),
    ] {
        let mut labels = LabelStore::open(&store).unwrap();
        let mut reader = store.reader().unwrap();
        let id = labels
            .write(&mut store, |tx| tx.intern_class(private("owner")))
            .unwrap();
        let current = |reader: &mut Reader, writer: &Store| {
            reader
                .read(|s| Ok(labels.current_for_event(s, writer)))
                .unwrap()
        };
        assert!(current(&mut reader, &store));
        assert_eq!(load(&mut reader).0.class_shape(id), labels.class_shape(id));
        if store.path() == path {
            let projection = store.projection_reader().unwrap();
            assert!(!current(&mut reader, projection.store()));
            drop(projection);
            drop(reader);
            drop(store);
            let reopened = Store::open(&path).unwrap();
            assert!(!current(&mut reopened.reader().unwrap(), &reopened));
        }
    }
}

#[test]
fn a_publication_reads_only_new_label_records_after_a_local_commit() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("publication")).unwrap();
    let mut writer = LabelStore::open(&store).unwrap();
    let last = writer
        .write(&mut store, |tx| {
            for i in 0..128 {
                tx.intern_class(private(&format!("owner-{i}")))?;
            }
            tx.intern_class(private("last"))
        })
        .unwrap();
    let mut reader = store.reader().unwrap();
    let cold = reader
        .read(|s| Ok(LabelStore::load_with_writer(s, &store)))
        .unwrap()
        .unwrap();
    let mut read = |store: &Store| {
        reader.take_work();
        store.take_work();
        let labels = reader
            .read(|s| Ok(LabelStore::load_with_writer(s, store)))
            .unwrap()
            .unwrap();
        let work = reader.take_work();
        let check = store.take_work();
        assert!(work.rows_read + check.rows_read <= 5);
        assert!(work.read_steps + check.read_steps < 200);
        labels
    };
    store.record_installation(LINEAGE, b"local").unwrap();
    let warm = read(&store);
    assert!(!warm.is_public(last));
    assert_eq!(warm.class_shape(last), cold.class_shape(last));
    assert_ne!(warm.label(last), cold.label(last));
    let next = writer
        .write(&mut store, |tx| tx.intern_class(private("next")))
        .unwrap();
    let extended = read(&store);
    assert_eq!(extended.class_shape(next), writer.class_shape(next));
    assert_eq!(extended.class_shape(last), cold.class_shape(last));
}

#[test]
fn a_reader_rejects_a_rewritten_class_even_after_a_local_commit() {
    for external_first in [true, false] {
        for (check_writer, publication) in
            [(false, false), (true, false), (false, true), (true, true)]
        {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("classes");
            let mut store = Store::open(&path).unwrap();
            let mut labels = LabelStore::open(&store).unwrap();
            let class = labels
                .write(&mut store, |tx| tx.intern_class(private("owner")))
                .unwrap();
            let mut reader = store.reader().unwrap();
            let load = |s: &commonfabric_core_store::binding::Snapshot<'_>, store: &Store| {
                if publication {
                    LabelStore::load_with_writer(s, store)
                } else {
                    LabelStore::load(s)
                }
            };
            reader.read(|s| Ok(load(s, &store))).unwrap().unwrap();
            let replace_class = || {
                Connection::open(&path)
                    .unwrap()
                    .execute("UPDATE label_dict SET class=x'ff' WHERE id=?", [class])
                    .unwrap();
            };
            if external_first {
                replace_class();
            }
            store.record_installation(LINEAGE, b"local").unwrap();
            if !external_first {
                replace_class();
            }
            reader
                .read(|s| {
                    if check_writer {
                        assert!(!labels.current_for_event(s, &store));
                    }
                    assert!(matches!(load(s, &store), Err(Error::Decode(_))));
                    Ok(())
                })
                .unwrap();
        }
    }
}

#[test]
fn a_local_append_does_not_hide_a_rewritten_class_from_a_reader() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("classes");
    let mut store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let first = labels
        .write(&mut store, |tx| tx.intern_class(private("first")))
        .unwrap();
    let mut reader = store.reader().unwrap();
    let (before, _) = load(&mut reader);
    assert_eq!(before.class_shape(first), labels.class_shape(first));
    labels
        .write(&mut store, |tx| tx.intern_class(private("second")))
        .unwrap();
    Connection::open(&path)
        .unwrap()
        .execute("UPDATE label_dict SET class=x'ff' WHERE id=?", [first])
        .unwrap();
    let result = reader.read(|s| Ok(LabelStore::load(s))).unwrap();
    assert!(matches!(result, Err(Error::Decode(_))));
}

#[test]
fn a_large_dictionary_reads_its_classes_once_per_snapshot() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("many")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let last = labels
        .write(&mut store, |tx| {
            for i in 0..512 {
                tx.intern_class(private(&format!("owner-{i}")))?;
            }
            tx.intern_class(private("last"))
        })
        .unwrap();
    let mut reader = store.reader().unwrap();
    for attempt in 0..3 {
        let (loaded, rows) = load(&mut reader);
        assert_eq!(loaded.class_shape(last), labels.class_shape(last));
        assert!(!loaded.is_public(last));
        if attempt == 0 {
            assert!(rows >= 1024);
        } else {
            assert!(rows <= 2, "{rows}");
        }
    }
}

/// A projection looks classes up in the table while the store adds others.
#[test]
fn a_shared_class_table_keeps_the_classes_that_it_was_taken_with() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("shapes")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let mut add = |labels: &mut LabelStore, name| {
        labels
            .write(&mut store, |tx| tx.intern_class(private(name)))
            .unwrap()
    };
    let ada = add(&mut labels, "ada");
    let before = labels.shapes();
    let bob = add(&mut labels, "bob");
    let after = labels.shapes();
    let shape = |id| labels.class_shape(id).unwrap();
    assert_eq!(before.get(shape(ada)), Some(&ada));
    assert_eq!(before.get(shape(bob)), None);
    for id in [ada, bob] {
        assert_eq!(after.get(shape(id)), Some(&id));
        assert_eq!(labels.find_class(shape(id)), Some(id));
    }
}

fn factored_private(name: &str) -> FactoredLabel {
    FactoredLabel::try_from(private(name)).unwrap()
}

/// Loads the labels on one reader connection. Gives them with the rows read.
fn load(reader: &mut Reader) -> (LabelStore, u64) {
    reader.take_work();
    let mut loaded = None;
    reader
        .read(|snapshot| {
            loaded = Some(LabelStore::load(snapshot));
            Ok(())
        })
        .unwrap();
    (loaded.unwrap().unwrap(), reader.take_work().rows_read)
}

#[test]
fn a_reader_loads_only_the_label_records_that_follow_its_last_load() {
    let directory = tempfile::tempdir().unwrap();
    // The writer vouches for the prefix across commits. Within a snapshot
    // the reader can reuse the same records on its own.
    let read = |reader: &mut Reader, store: &Store| {
        reader.take_work();
        let loaded = reader
            .read(|s| Ok(LabelStore::load_with_writer(s, store)))
            .unwrap()
            .unwrap();
        (loaded, reader.take_work().rows_read)
    };
    let mut again = vec![];
    for classes in [3, 60] {
        let path = directory.path().join(classes.to_string());
        let mut store = Store::open(path).unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        labels
            .write(&mut store, |tx| {
                for n in 0..classes {
                    tx.intern_class(private(&n.to_string()))?;
                }
                tx.record_policy((LINEAGE, PolicyId(0)), policy(Some("owner")))
            })
            .unwrap();
        let mut reader = store.reader().unwrap();
        let (_, first) = read(&mut reader, &store);
        assert!(first > classes, "{first}");
        let (_, second) = load(&mut reader);

        let (class, id) = labels
            .write(&mut store, |tx| {
                let id = tx.intern_class(private("new"))?;
                tx.record_policy((LINEAGE, PolicyId(1)), policy(None))?;
                tx.record_grant(grant(1, "release", "alice", Some(30)))?;
                Ok((factored_private("new"), id))
            })
            .unwrap();
        let (current, third) = read(&mut reader, &store);
        assert_eq!(current.position(), labels.position());
        assert_eq!(*current.shapes(), *labels.shapes());
        assert_eq!(current.find_class(&class), Some(id));
        assert_eq!(current.class_shape(id), labels.class_shape(id));
        assert_eq!(load(&mut reader).0.shapes(), current.shapes());
        again.push((second, third));
    }
    // What a later load reads does not grow with the table.
    assert_eq!(again[0], again[1]);
}

#[test]
fn a_reader_keeps_no_class_that_was_rolled_back() {
    let directory = tempfile::tempdir().unwrap();
    let mut store = Store::open(directory.path().join("space")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    labels
        .write(&mut store, |tx| tx.intern_class(private("first")))
        .unwrap();
    let mut reader = store.reader().unwrap();
    let mut lost = None;
    let error = labels.write::<()>(&mut store, |tx| {
        let id = tx.intern_class(private("lost"))?;
        // The reader loads while the transaction is open.
        assert_eq!(load(&mut reader).0.class_shape(id), None);
        lost = Some(id);
        Err(Error::Write("rolled back"))
    });
    assert!(error.is_err());
    // A class that a request adds for itself is not stored either.
    load(&mut reader)
        .0
        .stage_class(&factored_private("lost"))
        .unwrap();
    // The other class takes the number of the first.
    let mut labels = LabelStore::open(&store).unwrap();
    let kept = labels
        .write(&mut store, |tx| tx.intern_class(private("kept")))
        .unwrap();
    assert_eq!(Some(kept), lost);
    for current in [LabelStore::open(&store).unwrap(), load(&mut reader).0] {
        assert_eq!(current.class_shape(kept), labels.class_shape(kept));
        assert_eq!(current.find_class(&factored_private("lost")), None);
    }
}

#[test]
fn a_reader_drops_its_label_records_after_a_restore() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("space");
    let mut store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let [ada, bob, eve] = ["ada", "bob", "eve"].map(|name| {
        labels
            .write(&mut store, |tx| tx.intern_class(private(name)))
            .unwrap()
    });
    let mut reader = store.reader().unwrap();
    let (before, _) = load(&mut reader);

    // A table with as many records as before, but others: only the generation
    // of the database tells the two apart.
    let db = Connection::open(&path).unwrap();
    let record = |id: LabelClassId| {
        db.query_row("SELECT class FROM label_dict WHERE id = ?", [id], |row| {
            row.get::<_, Vec<u8>>(0)
        })
        .unwrap()
    };
    let records = [(bob, record(eve)), (eve, record(bob))];
    db.execute("DELETE FROM label_dict WHERE id >= ?", [bob])
        .unwrap();
    for (id, class) in records {
        db.execute(
            "INSERT INTO label_dict (id, class) VALUES (?, ?)",
            params![id, class],
        )
        .unwrap();
    }
    db.execute(
        "INSERT INTO meta VALUES ('generation', ?)",
        [1_u64.to_le_bytes()],
    )
    .unwrap();
    let (after, _) = load(&mut reader);
    for (id, former) in [(ada, ada), (bob, eve), (eve, bob)] {
        assert_eq!(after.class_shape(id), before.class_shape(former));
    }

    // A shorter table.
    db.execute("DELETE FROM label_dict WHERE id = ?", [eve])
        .unwrap();
    let (after, _) = load(&mut reader);
    assert_eq!(after.class_shape(eve), None);
    assert_eq!(after.class_shape(bob), before.class_shape(eve));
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
            tx.record_policy((LINEAGE, PolicyId(0)), declared.clone())?;
            tx.record_grant(active.clone())?;
            tx.upsert_row(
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
            let mut tighter = declared.clone();
            tighter
                .confidentiality
                .clauses
                .extend(policy(Some("rolled-back")).confidentiality.clauses);
            tx.record_policy((LINEAGE, PolicyId(0)), tighter)?;
            tx.record_grant(grant(2, "release", "rolled-back", None))?;
            tx.record_revocation(active.id)?;
            tx.record_consumed_claim(ConsumedClaim {
                class,
                id: [30; 32],
            })?;
            tx.upsert_row(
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
        assert_eq!(labels.policies()[&(LINEAGE, PolicyId(0))], declared);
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
            let clearance =
                Clearance::new(&make_principal(15, &owner), &[], labels.position(), None);
            assert!(clearance.allows(shape));
            let source = fixture_declaration(&labels.policies()[&(LINEAGE, PolicyId(0))]);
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
            tx.record_policy((LINEAGE, PolicyId(0)), policy(None))?;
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
            tx.record_policy((LINEAGE, PolicyId(0)), policy(Some("owner")))?;
            tx.record_grant(oversized)?;
            tx.upsert_row(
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
            tx.record_policy((LINEAGE, PolicyId(0)), policy(Some("owner")))?;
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
        ("policies", "policy", 1, b"\x01CRPL\x01", "policy frame", 6),
        (
            "policies",
            "policy",
            1,
            b"CRPL\x01",
            "unscoped policy declaration has no owning lineage",
            0,
        ),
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
fn store_11_locates_nested_atom_variant_and_type_errors() {
    let directory = tempfile::tempdir().unwrap();
    let atom = Atom::Runtime {
        environment: RuntimeEnvironment::Local {
            device_id: "device".into(),
            platform: None,
            app_id: None,
            attestation: None,
        },
    };
    let mut bytes = vec![1, 0];
    bytes.extend(rmp_serde::to_vec_named(&atom).unwrap());
    let kind = bytes
        .windows(5)
        .position(|window| window == b"local")
        .unwrap();
    let mut unknown_variant = bytes.clone();
    unknown_variant[kind..kind + 5].copy_from_slice(b"alien");
    let mut wrong_field_type = vec![1, 1];
    wrong_field_type.extend(
        rmp_serde::to_vec_named(&IntegrityAtom::PolicyCertified {
            policy_id: "certified".into(),
            enforcer: Some(user("device")),
        })
        .unwrap(),
    );
    let device = wrong_field_type
        .windows(6)
        .position(|window| window == b"device")
        .unwrap();
    wrong_field_type.splice(device - 1..device + 6, [0xcd, 0x01, 0x00]);
    for (name, bytes, check, detail, field, offset) in [
        (
            "variant",
            unknown_variant,
            "unknown payload variant",
            "alien",
            "confidentiality atom.runtime.environment.kind",
            kind - 1,
        ),
        (
            "type",
            wrong_field_type,
            "wrong payload field type",
            "expected a string",
            "integrity atom.policy_certified.enforcer.user",
            device - 1,
        ),
    ] {
        let path = directory.path().join(name);
        seed_metadata(&path);
        Connection::open(&path)
            .unwrap()
            .execute("UPDATE label_atoms SET atom = ? WHERE id = 0", [bytes])
            .unwrap();
        let store = Store::open(&path).unwrap();
        let Err(Error::Decode(error)) = LabelStore::open(&store) else {
            panic!("invalid nested atom must fail closed");
        };
        assert_eq!(
            (error.table, error.id, error.check),
            ("label_atoms", 0, check),
            "{error}"
        );
        assert_eq!(error.field.as_deref(), Some(field), "{error}");
        assert!(error.detail.as_deref().unwrap().contains(detail), "{error}");
        assert_eq!(error.offset, offset, "{error}");
    }
}

/// LABEL-129. A server that cannot read these bytes cannot open the space, so
/// their form may not change.
#[test]
fn the_stored_evidence_of_a_press_keeps_its_bytes() {
    let claim = IntegrityAtom::PromptSlotBound(Box::new(CommandCapture {
        kernel_name: "kernel".into(),
        subject: "did:ada".into(),
        surface: "bakery".into(),
        event_id: "e1".into(),
        value_digest: [2; 32],
    }));
    // The version of the record, the kind of atom, and a map in MessagePack.
    let mut bytes = b"\x01\x01\x81\xb1prompt_slot_bound\x85".to_vec();
    bytes.extend(b"\xabkernel_name\xa6kernel\xa7subject\xa7did:ada");
    bytes.extend(b"\xa7surface\xa6bakery\xa8event_id\xa2e1");
    bytes.extend(b"\xacvalue_digest\xdc\x00\x20");
    bytes.extend([2; 32]);
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("press");
    let mut store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let label = Label {
        confidentiality: vec![],
        integrity: vec![claim.clone()],
    };
    let class = labels
        .write(&mut store, |tx| tx.intern_class(label))
        .unwrap();
    let stored: Vec<u8> = Connection::open(&path)
        .unwrap()
        .query_row("SELECT atom FROM label_atoms", [], |row| row.get(0))
        .unwrap();
    assert_eq!(stored, bytes);
    drop((labels, store));
    let store = Store::open(&path).unwrap();
    let labels = LabelStore::open(&store).unwrap();
    let label = labels.label(class).unwrap();
    let shape = labels.dictionary().resolve(label).unwrap();
    assert_eq!(shape.integrity(), [claim]);
}

#[test]
fn store_11_locates_the_fields_that_fail_grant_replay() {
    let directory = tempfile::tempdir().unwrap();
    let grant_id = [9_u8; 32];
    let mut revocation = vec![1, 1];
    revocation.extend(rmp_serde::to_vec_named(&grant_id).unwrap());
    let claim_id = [88; 32];
    let claim_record = |class| {
        let mut bytes = vec![1, 2];
        bytes.extend(
            rmp_serde::to_vec_named(&ConsumedClaim {
                class,
                id: claim_id,
            })
            .unwrap(),
        );
        bytes
    };
    for (name, bytes, check, field, offset) in [
        ("grant", None, "duplicate grant ID", "grant.id", 6),
        (
            "revocation",
            Some(revocation),
            "revocation refers to an absent or revoked grant",
            "revocation.id",
            2,
        ),
        (
            "class",
            Some(claim_record(99)),
            "consumed claim refers to an unknown class",
            "consumed claim.class",
            9,
        ),
        (
            "claim",
            Some(claim_record(1)),
            "claim already consumed in this class",
            "consumed claim.class/id",
            9,
        ),
    ] {
        let path = directory.path().join(name);
        seed_metadata(&path);
        let mut store = Store::open(&path).unwrap();
        LabelStore::open(&store)
            .unwrap()
            .write(&mut store, |tx| {
                tx.record_consumed_claim(ConsumedClaim {
                    class: 1,
                    id: claim_id,
                })
            })
            .unwrap();
        drop(store);
        let sqlite = Connection::open(&path).unwrap();
        if let Some(bytes) = bytes {
            sqlite
                .execute("INSERT INTO grants VALUES (3, ?)", [bytes])
                .unwrap();
        } else {
            sqlite
                .execute(
                    "INSERT INTO grants SELECT 3, record FROM grants WHERE id = 1",
                    [],
                )
                .unwrap();
        }
        drop(sqlite);
        let store = Store::open(&path).unwrap();
        let Err(Error::Decode(error)) = LabelStore::open(&store) else {
            panic!("invalid log record must fail closed");
        };
        assert_eq!(
            (error.table, error.id, error.check, error.offset),
            ("grants", 3, check, offset)
        );
        assert_eq!(error.field.as_deref(), Some(field));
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

#[test]
fn a_restored_generation_rejects_label_state_even_with_the_same_instance_and_heads() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("original");
    let backup = directory.path().join("backup");
    seed_metadata(&path);
    let store = Store::open(&path).unwrap();
    let mut stale = LabelStore::open(&store).unwrap();
    store.park().unwrap();

    Connection::open(&path)
        .unwrap()
        .execute("VACUUM INTO ?", [backup.to_str().unwrap()])
        .unwrap();
    Connection::open(&backup)
        .unwrap()
        .execute(
            "INSERT INTO meta VALUES ('generation', ?)",
            [1_u64.to_le_bytes()],
        )
        .unwrap();
    std::fs::rename(&backup, &path).unwrap();

    let mut store = Store::open(&path).unwrap();
    assert!(matches!(
        stale.write::<()>(&mut store, |_| panic!("stale writer called")),
        Err(Error::Write(
            "label state is stale; reopen it before writing"
        ))
    ));
    let mut current = LabelStore::open(&store).unwrap();
    assert_eq!(current.position(), stale.position());
    current
        .write(&mut store, |tx| tx.intern_class(private("new")))
        .unwrap();
}

#[test]
fn policies_with_the_same_id_belong_to_their_own_installed_lineages() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("policy-lineages");
    let mut store = Store::open(&path).unwrap();
    let mut left = relation_plan();
    let mut right = relation_plan();
    let id = PolicyId(0);
    left.policies.insert(id, policy(Some("left")));
    right.header.lineage = LineageId([4; 32]);
    right.policies.insert(id, policy(Some("right")));
    let declarations = BTreeMap::from([
        ((left.header.lineage, id), left.policies[&id].clone()),
        ((right.header.lineage, id), right.policies[&id].clone()),
    ]);
    store.install_plan(&left).unwrap();
    store.install_plan(&right).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    labels
        .write(&mut store, |tx| {
            for (&key, policy) in &declarations {
                tx.record_policy(key, policy.clone())?;
            }
            Ok(())
        })
        .unwrap();
    assert_eq!(labels.policies(), &declarations);
    drop(store);

    let store = Store::open(&path).unwrap();
    let reopened = LabelStore::open(&store).unwrap();
    assert_eq!(reopened.policies(), &declarations);
}

#[test]
fn integrity_and_provenance_cannot_create_another_claim_scope() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("claim-scope");
    let mut store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let claims = labels
        .write(&mut store, |tx| {
            let id = [41; 32];
            let mut label = private("owner");
            label.integrity = vec![authored("owner")];
            let authored = ConsumedClaim {
                class: tx.intern_class(label.clone())?,
                id,
            };
            label.integrity = vec![
                certified(),
                IntegrityAtom::RuntimeImage {
                    image_hash: "admitted".into(),
                },
            ];
            let certified = ConsumedClaim {
                class: tx.intern_class(label.clone())?,
                id,
            };
            let different = ConsumedClaim {
                class: tx.intern_class(private("other"))?,
                id,
            };
            tx.record_consumed_claim(authored)?;
            assert_ne!(authored.class, certified.class);
            Ok([authored, certified, different])
        })
        .unwrap();
    let [authored, certified, different] = claims;
    for reopen in [false, true] {
        if reopen {
            drop(store);
            store = Store::open(&path).unwrap();
            labels = LabelStore::open(&store).unwrap();
        }
        assert!(labels.is_consumed(&authored));
        assert!(labels.is_consumed(&certified));
        assert!(!labels.is_consumed(&different));
        assert!(matches!(
            labels.write(&mut store, |tx| tx.record_consumed_claim(certified)),
            Err(Error::Write("claim already consumed in this class"))
        ));
        assert_eq!(labels.position().grants, 1);
    }
}

#[test]
fn kernel_equivalent_confidentiality_expressions_share_a_claim_scope() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("equivalent-claim-scope");
    let mut store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let owner = private("owner");
    let through_exchange = factored(
        Label::default(),
        &Exchange {
            default_ceiling: owner.confidentiality.clone(),
            lower_ceiling: owner.confidentiality.clone(),
            release_condition: Vec::new(),
        },
    );
    let id = [42; 32];
    let [plain, exchange] = labels
        .write(&mut store, |tx| {
            let plain = ConsumedClaim {
                class: tx.intern_class(owner)?,
                id,
            };
            let exchange = ConsumedClaim {
                class: tx.intern_class_shape(&through_exchange)?,
                id,
            };
            tx.record_consumed_claim(plain)?;
            Ok([plain, exchange])
        })
        .unwrap();
    assert_ne!(plain.class, exchange.class);
    let plain_shape = labels.class_shape(plain.class).unwrap();
    let exchange_shape = labels.class_shape(exchange.class).unwrap();
    assert_ne!(plain_shape, exchange_shape);
    assert!(plain_shape.confidentiality_equivalent(exchange_shape));

    let verify = |labels: &mut LabelStore, store: &mut Store| {
        assert!(labels.is_consumed(&exchange));
        assert!(matches!(
            labels.write(store, |tx| tx.record_consumed_claim(exchange)),
            Err(Error::Write("claim already consumed in this class"))
        ));
        assert_eq!(labels.position().grants, 1);
    };
    verify(&mut labels, &mut store);
    drop(store);

    let mut store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    verify(&mut labels, &mut store);
}

#[test]
fn reopens_independent_exchange_deadlines_with_the_same_class_id() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("exchange-deadlines");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let exchange = |default, release| {
        factored(
            Label::default(),
            &Exchange {
                default_ceiling: vec![vec![user("owner")], vec![Atom::Expires(default)]],
                lower_ceiling: vec![vec![user("reader")]],
                release_condition: vec![vec![Atom::Expires(release)]],
            },
        )
    };
    let first = exchange(10, 20);
    let second = exchange(15, 31);
    let class = labels
        .write(&mut store, |tx| {
            let class = tx.intern_class_shape(&first)?;
            assert_eq!(tx.intern_class_shape(&second)?, class);
            for (number, label) in [(1, &first), (2, &second)] {
                let row = row(
                    number,
                    RowLabels {
                        existence: class,
                        ..Default::default()
                    },
                );
                tx.upsert_row_with_deadlines(
                    RELATION,
                    &row,
                    &[
                        (LabelPosition::RowExistence, label.clone()),
                        (LabelPosition::Visibility(Index::Owner), label.clone()),
                        (LabelPosition::Visibility(Index::Inverse(10)), label.clone()),
                    ],
                )?;
            }
            Ok(class)
        })
        .unwrap();
    let verify = |store: &Store| {
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let mut labels = LabelStore::load(snapshot).unwrap();
                for (number, expected, default, release) in
                    [(1, &first, 10, 20), (2, &second, 15, 31)]
                {
                    let row = snapshot.get(RELATION, &[number; 32])?.unwrap();
                    assert_eq!(row.labels.existence, class);
                    let handle = labels
                        .row_label(snapshot, RELATION, &row, LabelPosition::RowExistence)
                        .unwrap();
                    let resolved = labels.dictionary().resolve(&handle).unwrap();
                    assert_eq!(resolved, expected);
                    for (name, last_allowed) in [("owner", default), ("reader", release)] {
                        let facts = [user(name)];
                        for (now, allowed) in [(last_allowed, true), (last_allowed + 1, false)] {
                            let principal = make_principal(now, &facts);
                            assert_eq!(
                                Clearance::new(&principal, &[], labels.position(), None)
                                    .allows(resolved),
                                allowed
                            );
                        }
                    }
                }
                Ok(())
            })
            .unwrap();
    };
    verify(&store);
    drop(store);

    let mut store = Store::open(&path).unwrap();
    verify(&store);
    let mut labels = LabelStore::open(&store).unwrap();
    let mut rewritten = row(
        1,
        RowLabels {
            existence: class,
            ..Default::default()
        },
    );
    rewritten.expiry = Some(commonfabric_core_store::TimestampSecs(20));
    assert!(matches!(
        labels.write(&mut store, |tx| tx.upsert_row(RELATION, &rewritten)),
        Err(Error::Write(
            "replacement requires explicit deadline bindings"
        ))
    ));
    verify(&store);
    labels
        .write(&mut store, |tx| {
            assert!(tx.delete_row(RELATION, &rewritten.id)?);
            // Reuse the row ID with a scalar deadline.
            tx.upsert_row(RELATION, &rewritten)
        })
        .unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let mut labels = LabelStore::load(snapshot).unwrap();
            let handle = labels
                .row_label(snapshot, RELATION, &rewritten, LabelPosition::RowExistence)
                .unwrap();
            assert_eq!(
                labels.dictionary().resolve(&handle).unwrap(),
                &exchange(20, 20)
            );
            Ok(())
        })
        .unwrap();
}

#[test]
fn equal_classes_keep_independent_deadlines_at_each_row_position() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("positional-deadlines");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let existence = expiry_label(10);
    let field = expiry_label(20);
    let bindings = [
        (LabelPosition::RowExistence, existence.clone()),
        (LabelPosition::Field(10), field.clone()),
        (LabelPosition::RowDeclared, expiry_label(11)),
        (LabelPosition::RowDerived, expiry_label(12)),
        (LabelPosition::RowIntegrity, expiry_label(13)),
        (LabelPosition::RowLink, expiry_label(14)),
        (LabelPosition::RefLink(10), expiry_label(15)),
        (LabelPosition::RefSupplier(10), expiry_label(16)),
        (LabelPosition::RefRequirement(10), expiry_label(17)),
    ];
    let class = labels
        .write(&mut store, |tx| {
            let class = tx.intern_class_shape(&existence)?;
            assert_eq!(tx.intern_class_shape(&field)?, class);
            let mut row = row(
                1,
                RowLabels {
                    existence: class,
                    declared: class,
                    derived: class,
                    integrity: class,
                    link: class,
                },
            );
            row.field_labels.insert(10, class);
            row.reference_labels.insert(
                10,
                ReferenceLabels {
                    link: class,
                    supplier: class,
                    requirement: class,
                },
            );
            row.expiry = Some(commonfabric_core_store::TimestampSecs(30));
            tx.upsert_row_with_deadlines(RELATION, &row, &bindings)?;
            Ok(class)
        })
        .unwrap();
    drop(store);

    let store = Store::open(&path).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let mut labels = LabelStore::load(snapshot).unwrap();
            let row = snapshot.get(RELATION, &[1; 32])?.unwrap();
            assert_eq!(row.labels.existence, class);
            assert_eq!(row.field_labels[&10], class);
            for (slot, expected) in bindings.into_iter().chain([
                (LabelPosition::Visibility(Index::Owner), expiry_label(30)),
                (
                    LabelPosition::Visibility(Index::Inverse(10)),
                    expiry_label(30),
                ),
            ]) {
                let handle = labels.row_label(snapshot, RELATION, &row, slot).unwrap();
                assert_eq!(labels.dictionary().resolve(&handle).unwrap(), &expected);
            }
            Ok(())
        })
        .unwrap();
}

#[test]
fn shared_row_writes_clear_exact_deadlines_on_delete_and_replace() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("cleared-deadlines");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let exact = expiry_label(10);
    let row = labels
        .write(&mut store, |tx| {
            let class = tx.intern_class_shape(&exact)?;
            let mut row = row(
                1,
                RowLabels {
                    existence: class,
                    ..Default::default()
                },
            );
            row.expiry = Some(commonfabric_core_store::TimestampSecs(20));
            tx.upsert_row_with_deadlines(
                RELATION,
                &row,
                &[(LabelPosition::RowExistence, exact.clone())],
            )?;
            Ok(row)
        })
        .unwrap();
    store
        .write(|writer| {
            assert!(writer.delete(RELATION, &row.id)?);
            Ok(())
        })
        .unwrap();
    labels
        .write(&mut store, |tx| tx.upsert_row(RELATION, &row))
        .unwrap();

    let verify = |store: &Store, expiry| {
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let mut labels = LabelStore::load(snapshot).unwrap();
                let row = snapshot.get(RELATION, &row.id)?.unwrap();
                let handle = labels
                    .row_label(snapshot, RELATION, &row, LabelPosition::RowExistence)
                    .unwrap();
                assert_eq!(
                    labels.dictionary().resolve(&handle).unwrap(),
                    &expiry_label(expiry)
                );
                Ok(())
            })
            .unwrap();
    };
    verify(&store, 20);
    labels
        .write(&mut store, |tx| {
            tx.upsert_row_with_deadlines(RELATION, &row, &[(LabelPosition::RowExistence, exact)])
        })
        .unwrap();
    verify(&store, 10);
    store.write(|writer| writer.upsert(RELATION, &row)).unwrap();
    drop(store);
    verify(&Store::open(&path).unwrap(), 20);
}

#[test]
fn opening_the_old_deadline_layout_preserves_class_wide_bindings() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("legacy-deadlines");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let exact = expiry_label(10);
    labels
        .write(&mut store, |tx| {
            let class = tx.intern_class_shape(&exact)?;
            let mut row = row(
                1,
                RowLabels {
                    existence: class,
                    ..Default::default()
                },
            );
            row.expiry = Some(commonfabric_core_store::TimestampSecs(20));
            row.field_labels.insert(10, class);
            tx.upsert_row_with_deadlines(
                RELATION,
                &row,
                &[(LabelPosition::RowExistence, exact.clone())],
            )
        })
        .unwrap();
    store.park().unwrap();
    Connection::open(&path)
        .unwrap()
        .execute_batch(
            "ALTER TABLE label_deadlines RENAME TO positional_deadlines;
         CREATE TABLE label_deadlines (
             lineage BLOB NOT NULL, relation INTEGER NOT NULL, row_id BLOB NOT NULL,
             class INTEGER NOT NULL, binding BLOB NOT NULL,
             PRIMARY KEY (lineage, relation, row_id, class)) WITHOUT ROWID;
         INSERT INTO label_deadlines SELECT lineage, relation, row_id, class, binding
             FROM positional_deadlines;
                 DROP TABLE positional_deadlines;
                 UPDATE meta SET v = x'33' WHERE k = 'format';",
        )
        .unwrap();

    let store = Store::open(&path).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let mut labels = LabelStore::load(snapshot).unwrap();
            let row = snapshot.get(RELATION, &[1; 32])?.unwrap();
            for slot in [LabelPosition::RowExistence, LabelPosition::Field(10)] {
                let handle = labels.row_label(snapshot, RELATION, &row, slot).unwrap();
                assert_eq!(labels.dictionary().resolve(&handle).unwrap(), &exact);
            }
            Ok(())
        })
        .unwrap();
}

fn expiry_label(deadline: u64) -> FactoredLabel {
    FactoredLabel::try_from(Label {
        confidentiality: vec![vec![Atom::Expires(deadline)]],
        integrity: Vec::new(),
    })
    .unwrap()
}

#[test]
fn unknown_label_ids_poison_the_batch_at_every_row_label_position() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("unknown-class");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let missing = 999;
    let edits: [fn(&mut Row, LabelClassId); 10] = [
        |row, id| row.labels.declared = id,
        |row, id| row.labels.derived = id,
        |row, id| row.labels.integrity = id,
        |row, id| row.labels.existence = id,
        |row, id| row.labels.link = id,
        |row, id| {
            row.field_labels.insert(10, id);
        },
        |row, id| row.reference_labels.get_mut(&10).unwrap().link = id,
        |row, id| row.reference_labels.get_mut(&10).unwrap().supplier = id,
        |row, id| row.reference_labels.get_mut(&10).unwrap().requirement = id,
        |row, id| {
            row.visibility.insert(Index::Owner, id);
        },
    ];
    for edit in edits {
        let error = labels
            .write(&mut store, |tx| {
                let class = tx.intern_class(private("tentative"))?;
                tx.record_policy((LINEAGE, PolicyId(0)), policy(None))?;
                tx.upsert_row(
                    RELATION,
                    &row(
                        1,
                        RowLabels {
                            existence: class,
                            ..Default::default()
                        },
                    ),
                )?;
                let mut bad = row(2, RowLabels::default());
                bad.reference_labels.insert(
                    10,
                    ReferenceLabels {
                        link: class,
                        supplier: class,
                        requirement: class,
                    },
                );
                edit(&mut bad, missing);
                assert!(matches!(
                    tx.upsert_row(RELATION, &bad),
                    Err(Error::Write("unknown durable row label class"))
                ));
                Ok(())
            })
            .unwrap_err();
        assert!(matches!(
            error,
            Error::Binding(commonfabric_core_store::binding::Error::WritePoisoned)
        ));
    }
    assert!(labels.policies().is_empty());
    assert!(labels.resolve(1).is_none());
    drop(store);
    let store = Store::open(&path).unwrap();
    store
        .reader()
        .unwrap()
        .read(|snapshot| {
            let labels = LabelStore::load(snapshot).unwrap();
            assert!(snapshot.scan_relation(RELATION)?.is_empty());
            assert!(labels.resolve(1).is_none());
            assert!(labels.policies().is_empty());
            Ok(())
        })
        .unwrap();
}

#[test]
fn cached_class_ids_are_rejected_after_same_path_database_replacement() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("space");
    let replacement = directory.path().join("replacement");
    seed_metadata(&path);
    seed_metadata(&replacement);
    let heads = |path: &Path| {
        Connection::open(path)
            .unwrap()
            .query_row(
                "SELECT (SELECT max(id) FROM label_atoms), (SELECT max(id) FROM label_dict),
                    (SELECT max(id) FROM policies), (SELECT max(id) FROM grants)",
                [],
                |row| Ok([row.get::<_, i64>(0)?, row.get(1)?, row.get(2)?, row.get(3)?]),
            )
            .unwrap()
    };
    assert_eq!(heads(&path), heads(&replacement));
    let store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    store.park().unwrap();

    std::fs::rename(&replacement, &path).unwrap();
    let mut store = Store::open(&path).unwrap();
    assert!(matches!(
        labels.write::<()>(&mut store, |_| panic!("replacement writer called")),
        Err(Error::Write("label state belongs to a different database"))
    ));
}

#[test]
fn t_label_3_persists_the_kernel_join_used_by_a_row() {
    let directory = tempfile::tempdir().unwrap();
    let path = directory.path().join("joined-class");
    let mut store = Store::open(&path).unwrap();
    store.install_plan(&relation_plan()).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let (left, right) = labels
        .write(&mut store, |tx| {
            Ok((
                tx.intern_class(private("left"))?,
                tx.intern_class(private("right"))?,
            ))
        })
        .unwrap();
    let left_handle = labels.label(left).unwrap().clone();
    let right_handle = labels.label(right).unwrap().clone();
    let joined = labels.join(&left_handle, &right_handle).unwrap();
    let shape = labels.dictionary().resolve(&joined).unwrap().clone();
    let class = labels
        .write(&mut store, |tx| {
            let class = tx.intern_class_shape(&shape)?;
            tx.upsert_row(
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
    assert_eq!(labels.resolve(class), Some(joined.class_id()));
    assert_ne!(left, class);
    assert_ne!(right, class);

    let decisions = |store: &Store, labels: &mut LabelStore| {
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let row = snapshot.get(RELATION, &[1; 32])?.unwrap();
                let stored = labels
                    .row_label(snapshot, RELATION, &row, LabelPosition::RowExistence)
                    .unwrap();
                let left = labels.label(left).unwrap().clone();
                let right = labels.label(right).unwrap().clone();
                let recomputed = labels.join(&left, &right).unwrap();
                assert_eq!(stored, recomputed);
                assert_eq!(labels.dictionary().resolve(&stored).unwrap(), &shape);
                let flows = [
                    labels.can_write(&left, &stored).unwrap(),
                    labels.can_write(&right, &stored).unwrap(),
                    labels.can_write(&stored, &left).unwrap(),
                    labels.can_write(&stored, &right).unwrap(),
                ];
                let clearance =
                    [vec![user("left"), user("right")], vec![user("left")]].map(|facts| {
                        let principal = make_principal(0, &facts);
                        Clearance::new(&principal, &[], labels.position(), None)
                            .allows(labels.dictionary().resolve(&stored).unwrap())
                    });
                Ok((row, flows, clearance))
            })
            .unwrap()
    };
    let before = decisions(&store, &mut labels);
    assert_eq!(before.1, [true, true, false, false]);
    assert_eq!(before.2, [true, false]);
    drop(store);

    let store = Store::open(&path).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    assert_eq!(decisions(&store, &mut labels), before);
}

#[test]
fn store_12_recovers_a_process_killed_on_either_side_of_co_commit() {
    const PATH: &str = "CF_STORE_CO_COMMIT_TEST_PATH";
    const PHASE: &str = "CF_STORE_CO_COMMIT_TEST_PHASE";
    const READY: &str = "co-commit fault point reached";
    let stop_for_kill = || {
        println!("{READY}");
        std::io::stdout().flush().unwrap();
        // The parent keeps this pipe open until it has killed the process.
        let _ = std::io::stdin().read_exact(&mut [0]);
        panic!("fault point returned without a process kill");
    };
    let policy_key = (LINEAGE, PolicyId(0));
    let pending_policy = policy(Some("owner"));
    let pending_grant = grant(1, "release", "owner", Some(30));
    if let Some(path) = std::env::var_os(PATH) {
        let mut store = Store::open(path).unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        let phase = std::env::var(PHASE).unwrap();
        labels
            .write(&mut store, |tx| {
                let class = tx.intern_class(private("owner"))?;
                tx.record_policy(policy_key, pending_policy)?;
                tx.record_grant(pending_grant)?;
                tx.upsert_row(
                    RELATION,
                    &row(
                        1,
                        RowLabels {
                            existence: class,
                            ..Default::default()
                        },
                    ),
                )?;
                if phase == "before" {
                    stop_for_kill();
                }
                Ok(())
            })
            .unwrap();
        assert_eq!(phase, "after");
        stop_for_kill();
        return;
    }

    let directory = tempfile::tempdir().unwrap();
    for (phase, present) in [("before", false), ("after", true)] {
        let path = directory.path().join(phase);
        let mut store = Store::open(&path).unwrap();
        store.install_plan(&relation_plan()).unwrap();
        let mut labels = LabelStore::open(&store).unwrap();
        labels
            .write(&mut store, |tx| {
                tx.upsert_row(RELATION, &row(0, RowLabels::default()))
            })
            .unwrap();
        store.park().unwrap();

        let mut child = Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "store_12_recovers_a_process_killed_on_either_side_of_co_commit",
                "--nocapture",
            ])
            .env(PATH, &path)
            .env(PHASE, phase)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let output = BufReader::new(child.stdout.take().unwrap());
        let reached = output.lines().any(|line| line.unwrap().contains(READY));
        if reached {
            child.kill().unwrap();
        }
        let status = child.wait().unwrap();
        assert!(
            reached,
            "child exited before the {phase} co-commit fault point: {status}"
        );
        assert!(!status.success());
        #[cfg(unix)]
        {
            use std::os::unix::process::ExitStatusExt;
            assert_eq!(status.signal(), Some(9));
        }

        let store = Store::open(&path).unwrap();
        store
            .reader()
            .unwrap()
            .read(|snapshot| {
                let labels = LabelStore::load(snapshot).unwrap();
                assert!(snapshot.get(RELATION, &[0; 32])?.is_some());
                let row = snapshot.get(RELATION, &[1; 32])?;
                assert_eq!(row.is_some(), present);
                assert_eq!(labels.resolve(1).is_some(), present);
                assert_eq!(
                    labels.policies().get(&policy_key),
                    present.then_some(&pending_policy)
                );
                assert_eq!(
                    labels.grant(&pending_grant.id),
                    present.then_some(&pending_grant)
                );
                assert_eq!(
                    (labels.position().policy, labels.position().grants),
                    (u64::from(present), u64::from(present))
                );
                if let Some(row) = row {
                    assert_eq!(row.labels.existence, 1);
                    assert_eq!(
                        labels.class_shape(1),
                        Some(&FactoredLabel::try_from(private("owner")).unwrap())
                    );
                }
                Ok(())
            })
            .unwrap();
    }
}

#[test]
fn policy_updates_compare_the_latest_staged_and_committed_declarations() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("monotone")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let key = (LINEAGE, PolicyId(9));
    assert!(
        labels
            .write(&mut store, |tx| {
                tx.record_policy(key, policy(Some("alice")))?;
                tx.record_policy(key, policy(None))
            })
            .is_err()
    );
    assert!(!labels.policies().contains_key(&key));
    labels
        .write(&mut store, |tx| {
            tx.record_policy(key, policy(None))?;
            tx.record_policy(key, policy(Some("alice")))
        })
        .unwrap();
    let position = labels.position();
    for weaker in [policy(None), policy(Some("bob")), guarded_policy()] {
        assert!(
            labels
                .write(&mut store, |tx| tx.record_policy(key, weaker))
                .is_err()
        );
        assert_eq!(labels.position(), position);
    }
    assert_eq!(labels.policies()[&key], policy(Some("alice")));
}

#[test]
fn a_writer_floor_can_rise_from_writing_for_a_principal_to_direct_authorship() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("floor")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let key = (LINEAGE, PolicyId(1));
    let floor = |kind, who: &str| PolicyDef {
        integrity: IntegrityExpr::Atom {
            atom: PolicyAtom {
                kind,
                parameters: vec![AtomParameter::Principal { value: who.into() }],
                guards: Default::default(),
                evidence: Default::default(),
            },
        },
        ..policy(None)
    };
    let either = floor(atom_kind::AUTHORED_FOR, "alice");
    let direct = floor(atom_kind::AUTHORED_BY, "alice");
    let mut record = |policy| labels.write(&mut store, |tx| tx.record_policy(key, policy));
    record(either.clone()).unwrap();
    assert!(record(floor(atom_kind::AUTHORED_BY, "bob")).is_err());
    record(direct).unwrap();
    assert!(record(either).is_err());
}

#[test]
fn tightening_a_writer_floor_cannot_remove_an_existing_requirement() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = Store::open(dir.path().join("floor")).unwrap();
    let mut labels = LabelStore::open(&store).unwrap();
    let key = (LINEAGE, PolicyId(1));
    let claim = |who: &str| IntegrityExpr::Atom {
        atom: PolicyAtom {
            kind: atom_kind::AUTHORED_BY,
            parameters: vec![AtomParameter::Principal { value: who.into() }],
            guards: Default::default(),
            evidence: Default::default(),
        },
    };
    let floor = |integrity| PolicyDef {
        integrity,
        ..policy(None)
    };
    let both = floor(IntegrityExpr::All {
        terms: vec![claim("alice"), claim("bob")],
    });
    labels
        .write(&mut store, |tx| {
            tx.record_policy(key, policy(None))?;
            tx.record_policy(key, floor(claim("alice")))?;
            tx.record_policy(key, both.clone())
        })
        .unwrap();
    for weaker in [
        policy(None),
        floor(claim("bob")),
        floor(IntegrityExpr::Any {
            terms: vec![claim("alice"), claim("bob")],
        }),
    ] {
        assert!(
            labels
                .write(&mut store, |tx| tx.record_policy(key, weaker))
                .is_err()
        );
        assert_eq!(labels.policies()[&key], both);
    }
}
