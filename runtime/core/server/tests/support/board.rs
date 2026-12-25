//! Installation and handler-driven board data for socket workloads.
use super::{bundle, installed};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::{auth::hex, exec_core::Bootstrap, http::PlanAssets};
use commonfabric_core_store::{
    binding::Store,
    schema::{RelationKey, Value},
};
use std::{fs, path::Path};

pub fn seed(
    dir: &Path,
    n: u8,
    source: &str,
    people: &[u8],
) -> (
    commonfabric_core_compiler::PlanLock,
    ExecutablePlan,
    PlanHash,
) {
    seed_members(dir, n, source, people, 1)
}

pub fn seed_members(
    dir: &Path,
    n: u8,
    source: &str,
    people: &[u8],
    count: u8,
) -> (
    commonfabric_core_compiler::PlanLock,
    ExecutablePlan,
    PlanHash,
) {
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let (plan, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let path = dir.join(format!("{}.plan", hex(&hash.0)));
    fs::write(&path, &compiled.plan_bytes).unwrap();
    let mut paths = vec![path];
    let mut inputs = bundle::singleton_inputs(&compiled.updated_lock);
    let wishes = inputs
        .iter()
        .filter_map(|&[i, r, f]| {
            plan.inputs
                .get(&InputId(i))
                .is_some_and(|def| def.wish.is_some())
                .then_some((r, f))
        })
        .collect::<Vec<_>>();
    inputs.retain(|[_, r, f]| !wishes.contains(&(*r, *f)));
    let mut members = std::collections::BTreeMap::new();
    while let Some((&input, interface)) =
        plan.inputs
            .iter()
            .find_map(|(id, def)| match plan.types[def.ty.0 as usize] {
                TypeDef::Reference {
                    kind: RefKind::Members { interface },
                } if inputs.iter().any(|v| v[0] == id.0) => Some((id, interface)),
                _ => None,
            })
    {
        let contract = &plan.interface.requires[&interface];
        use commonfabric_core_server::exec_core::MemberInput;
        let field = contract
            .outputs
            .iter()
            .find(|(_, f)| f.name.current.index_key() == b"title")
            .or_else(|| contract.outputs.first_key_value())
            .unwrap()
            .0
            .0;
        let input = input.0;
        let [_, r, f] = *inputs.iter().find(|v| v[0] == input).unwrap();
        inputs.retain(|v| (v[1], v[2]) != (r, f));
        let mut provider = compiled
            .links
            .iter()
            .map(|link| decode_executable(&link.plan_bytes).unwrap())
            .find(|p| p.interface.provides.contains_key(&interface))
            .unwrap();
        for sub in provider.sub_plans.values() {
            if let SubPlanTarget::Plan { hash } = sub.target {
                let link = compiled
                    .links
                    .iter()
                    .find(|l| l.plan_hash == hash.0)
                    .unwrap();
                let path = dir.join(format!("{}.plan", hex(&hash.0)));
                fs::write(&path, &link.plan_bytes).unwrap();
                paths.push(path);
            }
        }
        for i in 0..count {
            provider.header.lineage = LineageId([10 + i; 32]);
            // Give the live text ordering fixture two different defaults.
            if i == 1 {
                for constant in &mut provider.constants {
                    if let Constant::Value {
                        value: Literal::String { value },
                        ..
                    } = constant
                        && value.index_key() == b"Zulu"
                    {
                        *value = "Alpha".into();
                    }
                }
            }
            let path = if i == 0 {
                dir.join("note.plan")
            } else {
                dir.join(format!("note-{i}.plan"))
            };
            fs::write(&path, encode_executable(&provider).unwrap()).unwrap();
            if !paths.contains(&path) {
                paths.push(path);
            }
        }
        let collection = if compiled.updated_lock.fields[&r].active.get("archive") == Some(&f) {
            [9; 32]
        } else {
            [8; 32]
        };
        members.insert(
            input,
            MemberInput {
                collection,
                order: field,
            },
        );
    }
    let assets = PlanAssets::load(&paths).unwrap();
    installed::seed(
        dir,
        n,
        &plan,
        assets,
        people,
        Bootstrap {
            inputs,
            members,
            ..Default::default()
        },
    );
    (compiled.updated_lock, plan, hash)
}

/// Bind the card to the shared title written by the rename handler.
fn project_card(
    dir: &Path,
    plan: &ExecutablePlan,
    lock: &commonfabric_core_compiler::PlanLock,
    count: u8,
) {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_store::{
        events::{
            Admission, AdmissionConfig, EventTarget, IngressReservations, PrincipalId,
            ReadAdmission,
        },
        log::EventOutcome,
        sequencer::{BatchLimits, BatchOptions, EventOverlay, Sequencer},
        space::SpaceEvent,
    };
    use commonfabric_core_store::{
        instances::{Instance, InterfaceSource},
        schema::key::Kind,
    };
    let mut store = Store::open(installed::path(dir, 7)).unwrap();
    let members = (0..count)
        .map(|i| {
            let lineage = LineageId([10 + i; 32]);
            Instance {
                id: store.configured_instance(lineage).unwrap(),
                plan: store.active_plan(lineage).unwrap().unwrap(),
                owner: None,
                lineage,
            }
        })
        .collect::<Vec<_>>();
    let (relation, column) = lock
        .fields
        .iter()
        .find_map(|(&relation, fields)| {
            fields
                .active
                .get("cardTitle")
                .map(|&id| (RelationId(relation), FieldId(id)))
        })
        .unwrap();
    let source = RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let row = store
        .reader()
        .unwrap()
        .read(|s| s.scan_relation(source))
        .unwrap()
        .pop()
        .unwrap();
    let field = plan
        .inputs
        .values()
        .find_map(|input| match plan.types[input.ty.0 as usize] {
            TypeDef::Reference {
                kind: RefKind::Members { interface },
            } => plan.interface.requires[&interface]
                .outputs
                .iter()
                .find(|(_, f)| f.name.current.index_key() == b"title")
                .map(|(id, _)| FieldId(id.0)),
            _ => None,
        })
        .unwrap();
    // The subscriber renders the card. A separate export reads the archive.
    let mut collections = vec![(Id::from_bytes([8; 32]), 1u8)];
    if lock
        .exports
        .active
        .contains_key("input:entry#default.archive")
    {
        collections.push((Id::from_bytes([9; 32]), count));
    } else {
        collections[0].1 = count;
    }
    let config = AdmissionConfig::default();
    let block = IngressReservations::open(&mut store, config.block_size, 0, |_| Ok(()))
        .unwrap()
        .take_block(&mut store)
        .unwrap();
    let time = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_millis() as i64;
    let target = EventTarget {
        instance: *commonfabric_core_server::resolve::space_instance(&store)
            .unwrap()
            .as_bytes(),
        handler: commonfabric_core_exec::space_instance::SpaceVerbId::Bind as u32,
        owning_row: None,
    };
    let Admission::New(admission) = ReadAdmission::open(&store, config, block)
        .unwrap()
        .admit(
            PrincipalId(installed::id(1)),
            target,
            Some(vec![count; 32]),
            time,
            time,
        )
        .unwrap()
        .unwrap()
    else {
        panic!()
    };
    let binding = InterfaceSource {
        lineage: source.lineage.0,
        relation: relation.0,
        row: row.id,
        columns: [(field.0, column.0)].into(),
    };
    let inputs = collections
        .iter()
        .map(|(id, n)| (id.as_bytes(), n))
        .collect::<Vec<_>>();
    let digest = commonfabric_core_ir::bundle::content_hash(
        &rmp_serde::to_vec(&(
            inputs,
            members.iter().map(|m| m.id.as_bytes()).collect::<Vec<_>>(),
            &binding,
        ))
        .unwrap(),
    );
    let event = SpaceEvent {
        admission: &admission,
        space: installed::id(7),
        signer: None,
        review: None,
        provenance: None,
        arguments_digest: digest,
        now_ms: time,
    };
    let tmp = tempfile::tempdir().unwrap();
    let copy = tmp.path().join("replay.sqlite");
    rusqlite::Connection::open(store.path())
        .unwrap()
        .execute("VACUUM INTO ?", [copy.to_str().unwrap()])
        .unwrap();
    let report = Sequencer::open(&mut store, BatchLimits::default())
        .unwrap()
        .submit_space(
            &event,
            EventOverlay::new(EventOutcome::Accepted(vec![])),
            BatchOptions::default(),
            |tx| {
                for &(collection, count) in &collections {
                    for member in &members[..count as usize] {
                        tx.writer.project_interface(
                            collection,
                            member.id,
                            member,
                            binding.clone(),
                            &[(field, Kind::Text)].into(),
                        )?;
                    }
                }
                Ok(Value::Unit.into())
            },
        )
        .unwrap();
    let mut replay = Store::open(&copy).unwrap();
    store
        .read(|s| {
            Sequencer::open(&mut replay, BatchLimits::default())?.replay_batch(
                s,
                report.durable.generation,
                report.durable.batch,
                &mut |_, _, _| panic!(),
                BatchOptions::default(),
            )
        })
        .unwrap();
    for (collection, count) in collections {
        let rows = |db: &Store, batch| {
            db.read(|s| {
                s.projected_interfaces(
                    collection,
                    Some(field),
                    Some(batch),
                    &[],
                    |source, _| Ok(s.get(source.key(), &source.row)?.is_some()),
                    |_, _, _| panic!(),
                )
            })
            .unwrap()
        };
        assert!(rows(&replay, report.durable.batch - 1).is_empty());
        assert!(rows(&store, report.durable.batch - 1).is_empty());

        assert_eq!(rows(&store, report.durable.batch).len(), count as usize);
        assert_eq!(
            rows(&replay, report.durable.batch),
            rows(&store, report.durable.batch)
        );
    }
    store.park().unwrap();
}

pub async fn populate(
    dir: &Path,
    plan: &ExecutablePlan,
    lock: &commonfabric_core_compiler::PlanLock,
    size: u64,
) -> Value {
    populate_members(dir, plan, lock, size, 1).await
}

pub async fn populate_members(
    dir: &Path,
    plan: &ExecutablePlan,
    lock: &commonfabric_core_compiler::PlanLock,
    size: u64,
    count: u8,
) -> Value {
    use super::socket::key;
    use commonfabric_core_client::{Client, Credentials, Entity, Journal, at, parse_lenient};
    use serde_json::json;
    let instance = installed::root(dir, 7, &key(1), plan);
    let (addr, stop, task) = installed::serve_with_policy(
        dir,
        commonfabric_core_server::directory::CreationPolicy {
            max_file_bytes: 1024,
            max_pending_file_bytes: 1024,
            upload_lifetime_ms: 60000,
            ..Default::default()
        },
    )
    .await;
    let mut client = Client::connect(
        &format!("ws://{addr}"),
        std::sync::Arc::new(Credentials {
            signer: key(1),
            chain: vec![],
            scope: None,
            deployment: Some(key(99).did().clone()),
        }),
        Journal(dir.join("seed-journal")),
        None,
    )
    .await
    .unwrap();
    let base = parse_lenient(&format!("cf://{addr}/{}", key(7).did()), None).unwrap();
    let export = |name: &str| at(&base, Entity::Row(instance), vec![name.into()]).unwrap();
    let cards = plan.inputs.values().any(|input| {
        matches!(
            plan.types[input.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Members { .. }
            }
        )
    });
    if cards {
        let reply = client
            .call(
                &export("rename"),
                json!({"0":"Note"}),
                [89; 32],
                &mut |_| Ok(false),
            )
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    for start in (1..=size).step_by(256) {
        let items = (start..=size.min(start + 255))
            .map(|rank| json!({"0":rank}))
            .collect::<Vec<_>>();
        let event = commonfabric_core_ir::bundle::content_hash(&start.to_le_bytes());
        let reply = client
            .call(&export("append"), json!({"0":items}), event, &mut |_| {
                Ok(false)
            })
            .await
            .unwrap();
        assert_eq!(reply["status"], "committed", "{reply}");
    }
    let src = dir.join("board.png");
    fs::write(&src, b"board file").unwrap();
    let receipt = client
        .upload_file(installed::id(7), &src, "image/png")
        .await
        .unwrap();
    let reply = client
        .call(
            &export("attach"),
            json!({"0":receipt}),
            [88; 32],
            &mut |_| Ok(false),
        )
        .await
        .unwrap();
    assert_eq!(reply["status"], "committed", "{reply}");
    drop(client);
    stop.send(()).unwrap();
    task.await.unwrap().unwrap();
    if cards {
        project_card(dir, plan, lock, count);
    }
    let store = Store::open(installed::path(dir, 7)).unwrap();
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation: *plan
            .relations
            .iter()
            .find(|(_, d)| !d.indexes.is_empty())
            .unwrap()
            .0,
    };
    assert_eq!(
        store
            .reader()
            .unwrap()
            .read(|s| s.scan_relation(key))
            .unwrap()
            .len(),
        size as usize
    );
    store.park().unwrap();
    Value::Blob(Box::new(commonfabric_core_store::schema::BlobRef {
        space: installed::id(7),
        hash: commonfabric_core_ir::bundle::content_hash(b"board file"),
        media_type: "image/png".into(),
        size: 10,
        upload: None,
    }))
}

/// The append handler mints opaque row IDs and occurrence keys. Check
/// their uniqueness and the ranks carried by the actual row fields.
pub fn check_window(input: &mut commonfabric_core_protocol::wire::Reader<'_>) -> f64 {
    let mut ids = std::collections::BTreeSet::new();
    let mut occurrences = std::collections::BTreeSet::new();
    let mut ranks = vec![];
    for _ in 0..50 {
        let _relation = input.u32().unwrap();
        assert!(ids.insert(input.fixed::<32>().unwrap()));
        // The version of a row is a position, and a client is told none.
        assert_eq!(input.u64().unwrap(), 0);
        assert_eq!(input.u32().unwrap(), 0);
        assert_eq!(input.byte().unwrap(), 1);
        assert!(occurrences.insert(input.u64().unwrap()));
        assert_eq!(input.byte().unwrap(), 0);
        assert_eq!(input.u32().unwrap(), 1);
        let _field = input.u32().unwrap();
        assert_eq!(input.u32().unwrap(), 0);
        assert_eq!(input.byte().unwrap(), 1);
        assert_eq!(input.byte().unwrap(), 3);
        ranks.push(f64::from_bits(input.u64().unwrap()));
    }
    ranks.sort_by(f64::total_cmp);
    assert!(ranks.windows(2).all(|pair| pair[1] == pair[0] + 1.0));
    ranks[49]
}
