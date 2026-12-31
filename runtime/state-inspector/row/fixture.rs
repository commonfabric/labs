//! Creates an offline operator backup with the native row and journal writers.

#[allow(dead_code)]
#[path = "../../core/tests/browser/fixture.rs"]
mod fixture;
use commonfabric_core_exec::space_instance::{
    Genesis, InvitationSettings, Invite, PrincipalId, Review, ReviewSurface, Role, Session,
    SignedReview, SpaceInstance, SpaceVerb, space_review_signing_bytes,
};
use commonfabric_core_ir::{bundle::content_hash, plan::executable_hash};
use commonfabric_core_kernel::{
    Label,
    trusted::{Evidence, SessionCrypto, Values},
};
use commonfabric_core_store::{
    binding::{Row, RowLabels, SourceFiles, SourcePlan, Store},
    history::Branch,
    instances::{Binding, Instance, Labeled, Link, Source},
    labels::LabelStore,
    log::EventOutcome,
    outbox,
    schema::{RelationKey, Value},
    sequencer::*,
};

mod follow_fixture;

struct Crypto;

impl SessionCrypto for Crypto {
    fn verify_principal(&self, key: &[u8; 32], _: &[u8], bytes: &[u8], signature: &[u8]) -> bool {
        signature == content_hash(&[key.as_slice(), bytes].concat())
    }

    fn decode(&self, _: &str) -> Option<Evidence> {
        None
    }

    fn disclosure_digest(&self, _: &Values) -> String {
        String::new()
    }
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let file = std::env::args().nth(1).unwrap();
    match std::env::args().nth(2).as_deref() {
        Some("--follow") => return follow_fixture::create(&file, None),
        Some("--recompiled") => return follow_fixture::recompiled(&file, false),
        Some("--edited-bundle") => return follow_fixture::recompiled(&file, true),
        Some("--standalone-import") => {
            use commonfabric_core_verify::{InstalledPlan, with_plan_imports};
            let child = fixture::fixture();
            let hash = executable_hash(&child)?;
            let bytes = commonfabric_core_ir::plan::encode_executable(&child)?;
            let mut imports = [(
                hash,
                InstalledPlan::install_with_imports(&bytes, hash, &[])?,
            )]
            .into_iter()
            .collect();
            return with_plan_imports(&mut imports, || follow_fixture::create(&file, Some(hash)));
        }
        _ => {}
    }
    let owner = PrincipalId([1; 32]);
    if std::env::args().nth(2).as_deref() == Some("--worker") {
        return worker(&file, owner);
    }
    let space = [9; 32];
    let mut store = SpaceInstance::create(
        Store::open(&file)?,
        Genesis {
            space_id: space,
            first_owner: owner,
            root_lineage: None,
            created_at_ms: 10,
        },
        true,
    )?
    .into_store()?;
    let mut plan = fixture::fixture();
    if let Some(mode @ ("--rejected-child" | "--missing-child")) =
        std::env::args().nth(2).as_deref()
    {
        use commonfabric_core_ir::plan::{
            Prediction, SiteId, SubPlanMode, SubPlanTarget, SubPlanUse, SubPlanUseId, TemplateNode,
            encode_executable,
        };
        let mut child = fixture::fixture();
        let TemplateNode::Element { events, .. } =
            &mut child.templates.values_mut().next().unwrap().root
        else {
            unreachable!()
        };
        events.values_mut().next().unwrap().prediction = Prediction::SessionLocal;
        let hash = executable_hash(&child)?;
        if mode == "--rejected-child" {
            commonfabric_core_exec::space_instance::following::retain_imports(
                &mut store,
                vec![(hash, encode_executable(&child)?)],
            )?;
        }
        plan.sub_plans.insert(
            SubPlanUseId(0),
            SubPlanUse {
                site: SiteId([4; 32]),
                target: SubPlanTarget::Plan { hash },
                mode: SubPlanMode::Once,
                bindings: Default::default(),
            },
        );
        commonfabric_core_verify::PlanSchema::stored_bundle(
            &plan,
            executable_hash(&plan)?,
            &[(hash, child)],
        )?;
    }
    let lineage = plan.header.lineage;
    let files = SourceFiles {
        entry: "main.ts".into(),
        modules: [
            ("main.ts".into(), b"export default 1;".to_vec()),
            ("a.ts".into(), b"a".to_vec()),
            ("b.ts".into(), b"b".to_vec()),
        ]
        .into(),
        lock: b"{}".to_vec(),
    };
    store.prepare_instances()?;
    if std::env::args().nth(2).as_deref() == Some("--no-source") {
        store.install_plan(&plan)?;
    } else {
        store.install_plans_with_source(
            &[SourcePlan {
                plan: &plan,
                entry: "main.ts",
                export: "default",
                debug: None,
            }],
            &files.record("test")?,
            Some(&files),
        )?;
    }
    let hash = executable_hash(&plan)?;
    let id = store.configured_instance(lineage)?;
    store.write(|w| {
        w.initialize_root(Some(owner))?;
        w.install_root_candidate(Instance {
            id,
            owner: None,
            plan: hash,
            lineage,
        })?;
        w.set_root(Some(id))?;
        w.bind_name(owner, Role::Owner, "orders", Some(id))?;
        Ok(())
    })?;
    let key = RelationKey {
        lineage,
        relation: fixture::REL,
    };
    let indexes = store.indexes(key)?;
    let mut labels = LabelStore::open(&store)?;
    labels.write(&mut store, |tx| {
        let class = tx.intern_class(Label::default())?;
        tx.upsert_row(
            key,
            &Row {
                id: [7; 32],
                owner: *id.as_bytes(),
                partition: 0,
                issuer: None,
                labels: RowLabels {
                    declared: class,
                    existence: class,
                    ..Default::default()
                },
                expiry: None,
                version: 1,
                occurrence: None,
                fields: [(0, Value::Int(42))].into(),
                field_labels: [(0, class)].into(),
                reference_labels: Default::default(),
                visibility: indexes.iter().map(|&index| (index, class)).collect(),
            },
        )
    })?;
    let secret = [6; 32];
    let mut space_instance = SpaceInstance::open(store, true)?;
    space_instance.set_invitation_settings(InvitationSettings {
        invitation_by_secret: true,
        max_lifetime_ms: 200,
    });
    let invite_args = Invite {
        id: [8; 16],
        role: Role::Reader,
        addressee: None,
        max_uses: 1,
        expires_at_ms: 110,
        note: "audit",
        secret: Some(&secret),
        space_name: None,
        inviter_name: None,
    };
    let verb = SpaceVerb::Invite(invite_args);
    let nonce = space_instance
        .reviews()
        .issue_nonce(space, verb.id(), owner, false, 15, 60)
        .unwrap()
        .nonce;
    let review = Review {
        space_id: space,
        verb_id: verb.id(),
        args_digest: verb.args_digest(),
        nonce,
        gesture_time_ms: 18,
        surface: ReviewSurface::Terminal,
    };
    // A review's signature covers the `Sig_structure` of its signing bytes.
    let covered =
        commonfabric_core_identity::cose::to_be_signed(&space_review_signing_bytes(&review));
    let evidence = SignedReview {
        review,
        key: vec![],
        signature: content_hash(&[owner.0.to_vec(), covered].concat()).to_vec(),
    };
    space_instance
        .invite(
            &Crypto,
            Session {
                principal: owner,
                session_signing_key: owner.0,
                acts_for: false,
            },
            &[1; 16],
            invite_args,
            Some(&evidence),
            20,
        )
        .unwrap();
    let reader = PrincipalId([2; 32]);
    space_instance
        .redeem(
            Session {
                principal: reader,
                session_signing_key: reader.0,
                acts_for: false,
            },
            &[2; 16],
            [8; 16],
            Some(&secret),
            30,
        )
        .unwrap();
    let mut store = space_instance.into_store()?;
    let mut branch = Branch::fork(&mut store, owner, 15, 0)?;
    let event = QueuedEvent {
        ingress: 1,
        principal: owner.0,
        target: id.as_bytes().to_vec(),
        plan_hash: hash.0,
        arguments: vec![],
        retry_key: None,
        evidence: None,
        admitted_at_ms: 100,
        random_seed: [3; 32],
        provenance: None,
    };
    branch.record(
        &mut store,
        event.clone(),
        EventOverlay::new(EventOutcome::Accepted(vec![9])),
    )?;
    let mut seq = Sequencer::open(&mut store, BatchLimits::default())?;
    seq.submit(
        vec![event],
        &mut |_: &QueuedEvent, view: &mut OverlayView<'_>| {
            let mut overlay = EventOverlay::new(EventOutcome::Accepted(vec![4]));
            let mut r = view.get(key, &[7; 32])?.unwrap();
            r.version += 1;
            overlay.upserts.push((key, r));
            overlay.outbox.push(OutboxEntry {
                idempotency_key: [4; 32],
                sink: vec![5; 32],
                payload: vec![6],
                label: 0,
                principal: owner.0,
                expires_at_ms: 9999,
            });
            Ok(overlay)
        },
        BatchOptions {
            coarse_time_ms: 102,
            ..Default::default()
        },
    )?;
    drop(seq);
    if let Some(mode @ ("--damaged-release" | "--recorded-apply")) =
        std::env::args().nth(2).as_deref()
    {
        damaged_release(
            &mut store,
            owner,
            lineage.0,
            hash.0,
            mode == "--recorded-apply",
        )?;
    }
    drop(store);
    let db = rusqlite::Connection::open(file)?;
    db.execute_batch("CREATE TABLE outbox_attempts(request_id BLOB,attempt INTEGER,reservation BLOB); CREATE TABLE outbox_egress(request_id BLOB, attempt INTEGER, outcome BLOB);")?;
    db.execute_batch("CREATE TABLE outbox_responses(request_id BLOB, ingress INTEGER, response BLOB, label INTEGER)")?;
    db.execute(
        "INSERT INTO outbox_responses VALUES(?,2,?,0)",
        rusqlite::params![
            [4u8; 32],
            rmp_serde::to_vec_named(&outbox::OutboxResponse::Unknown)?
        ],
    )?;
    let input = Binding {
        source: Source::Value(Labeled {
            value: Value::Int(9),
            label: 0,
        }),
        fields: Default::default(),
        allow_skip: false,
    };
    db.execute(
        "INSERT INTO bindings VALUES(?,1,?)",
        rusqlite::params![id.as_bytes(), rmp_serde::to_vec(&input)?],
    )?;
    let link = Link {
        instance: *id.as_bytes(),
        relation: 0,
        row: [7; 32],
        field: 0,
        label: 0,
        supplier: 0,
        writable: false,
    };
    db.execute(
        "INSERT INTO overrides VALUES(?,0,0,?,?)",
        rusqlite::params![lineage.0, link.row, rmp_serde::to_vec(&link)?],
    )?;
    let binding = outbox::Binding {
        idempotent: true,
        response_role: None,
        plan: None,
        response_label: Label::default(),
        instance: *id.as_bytes(),
        handler: 0,
        owning_row: None,
    };
    let attempt = outbox::Reservation {
        idempotency_key: [4; 32],
        sink_id: [5; 32],
        digest: [6; 32],
        principal: owner.0,
        binding,
        reserved_at_ms: 111,
    };
    let outcome = outbox::Egress {
        response: outbox::OutboxResponse::Unknown,
        recorded_at_ms: 112,
        retry: false,
    };
    db.execute(
        "INSERT INTO outbox_attempts VALUES(?,1,?)",
        rusqlite::params![attempt.idempotency_key, rmp_serde::to_vec_named(&attempt)?],
    )?;
    db.execute(
        "INSERT INTO outbox_egress VALUES(?,1,?)",
        rusqlite::params![attempt.idempotency_key, rmp_serde::to_vec_named(&outcome)?],
    )?;
    Ok(())
}

fn writer_change() -> commonfabric_core_store::space::writer_audit::WriterChanges {
    use commonfabric_core_store::space::writer_audit::{WriterChange, WriterChanges, WriterGrant};
    WriterChanges::V1(vec![WriterChange {
        relation: 7,
        field: None,
        before: vec![WriterGrant::Reviewed(3)],
        after: vec![WriterGrant::Paired {
            handler: 3,
            action: "Post".into(),
            surface: "Room".into(),
            integrity: vec!["Room".into()],
        }],
    }])
}

fn worker(file: &str, owner: PrincipalId) -> Result<(), Box<dyn std::error::Error>> {
    use commonfabric_core_ir::plan::{Constant, Literal};
    use commonfabric_core_store::{
        binding::SourceInstall,
        events::{Admission, EventAdmission, EventTarget},
        members::{Role, Subject},
        space::writer_audit::WriterChanges,
    };
    let mut store = Store::open(file)?;
    store.set_member(Subject::Principal(owner), Some(Role::Owner))?;
    let mut plan = fixture::fixture();
    store.install_plan(&plan)?;
    plan.constants[0] = Constant::Value {
        ty: fixture::INT,
        value: Literal::Int { value: 2 },
    };
    for (n, changes) in [(1, writer_change()), (2, WriterChanges::V1(vec![]))] {
        let mut queue = EventAdmission::open(store, Default::default(), 0, |_| Ok(()))?;
        let target = EventTarget {
            instance: [42; 32],
            handler: 0,
            owning_row: None,
        };
        let Admission::New(entry) = queue.admit(owner, target, None, n, n).unwrap() else {
            panic!("Expected a new save")
        };
        store = queue.into_store();
        let files = SourceFiles {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), format!("// Edit {n}").into_bytes())].into(),
            lock: b"{}".to_vec(),
        };
        let plans = [SourcePlan {
            plan: &plan,
            entry: &files.entry,
            export: "default",
            debug: None,
        }];
        let record = files.record("test")?;
        let receipt =
            SpaceInstance::worker_save_receipt(&store, &entry, &plans, &files, &record, changes)?;
        let install =
            SourceInstall::with_receipt(entry, n, &plans, &record, &files, Some(receipt))?;
        Sequencer::open(&mut store, Default::default())?.save_source(install, None)?;
    }
    store.park()?;
    Ok(())
}

/// Model a directory whose first release survives only in a damaged
/// generation. The current plan and the link to its predecessor are intact.
fn damaged_release(
    store: &mut Store,
    owner: PrincipalId,
    lineage: [u8; 32],
    current: [u8; 32],
    recorded: bool,
) -> commonfabric_core_store::binding::Result<()> {
    use commonfabric_core_exec::space_instance::SPACE_LINEAGE;
    use commonfabric_core_ir::{identity::Id, plan::RelationId};

    use commonfabric_core_store::{
        kept::{Definition, Element},
        space::AdminChange,
    };
    let prior = [41; 32];
    store.write(|w| {
        for (batch, plan) in [(1, prior), (2, current)] {
            w.record_admin(
                batch,
                owner,
                AdminChange::Install {
                    writer_changes: (recorded && batch == 2).then(writer_change),
                    lineage,
                    plan,
                    bundle: None,
                },
            )?;
        }
        // The generations and release links use the private relations of
        // space_instance::following::cutover.
        let publish = |number, id, position, fields| {
            w.publish_projection(
                &Definition {
                    key: RelationKey {
                        lineage: SPACE_LINEAGE,
                        relation: RelationId(number),
                    },
                    indexes: Default::default(),
                },
                &[Element {
                    id: Id::from_bytes(id),
                    position,
                    fields,
                    existence: 0,
                    field_labels: Default::default(),
                    text: Default::default(),
                }],
            )
        };
        publish(7, prior, 1, [(1, Value::Bytes(vec![0]))].into())?;
        if recorded {
            return Ok(());
        }
        publish(
            8,
            [42; 32],
            2,
            [
                (1, Value::Bytes(current.to_vec())),
                (2, Value::Bytes(prior.to_vec())),
                (3, Value::Bytes(2u64.to_le_bytes().to_vec())),
                (4, Value::Bool(false)),
            ]
            .into(),
        )
    })
}
