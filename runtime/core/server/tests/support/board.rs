//! Stopped-directory installation and indexed board data for socket workloads.
use super::{bundle, installed};
use commonfabric_core_compiler::{CompileRequest, CompileResponse, LockMode, compile_in_process};
use commonfabric_core_ir::plan::*;
use commonfabric_core_server::{auth::hex, exec_core::Bootstrap, http::PlanAssets};
use commonfabric_core_store::{
    binding::{Row, Store},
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
    if let Some((&input, interface)) =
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
        use commonfabric_core_ir::identity::Id;
        use commonfabric_core_server::exec_core::MemberInput;
        use commonfabric_core_store::{
            instances::{InterfaceCell, InterfaceRow, Labeled},
            schema::key::Kind,
        };
        let field = contract.outputs.first_key_value().unwrap().0.0;
        let input = input.0;
        let [_, r, f] = *inputs.iter().find(|v| v[0] == input).unwrap();
        inputs.retain(|v| (v[1], v[2]) != (r, f));
        installed::create(dir, n, &super::socket::key(people[0]), &plan);
        let mut store = Store::open(installed::path(dir, n)).unwrap();
        store.prepare_instances().unwrap();
        let mut provider = compiled
            .links
            .iter()
            .map(|link| decode_executable(&link.plan_bytes).unwrap())
            .find(|p| p.interface.provides.contains_key(&interface))
            .unwrap();
        provider.header.lineage = LineageId([10; 32]);
        let hash = executable_hash(&provider).unwrap();
        let path = dir.join("note.plan");
        fs::write(&path, encode_executable(&provider).unwrap()).unwrap();
        paths.push(path);
        let instance = store.configured_instance(provider.header.lineage).unwrap();
        let row = InterfaceRow {
            instance: *instance.as_bytes(),
            plan: hash.0,
            existence: 0,
            allow_skip: false,
            fields: [(
                field,
                InterfaceCell::Value(Labeled {
                    label: 0,
                    value: Value::text(&"Note".into()),
                }),
            )]
            .into(),
        };
        let collection = [8; 32];
        store
            .write(|w| {
                w.put_interface(
                    Id::from_bytes(collection),
                    instance,
                    &row,
                    &[(FieldId(field), Kind::Text)].into(),
                    &[],
                )
            })
            .unwrap();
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

pub fn populate(
    dir: &Path,
    lock: &commonfabric_core_compiler::PlanLock,
    plan: &ExecutablePlan,
    size: u64,
) -> Value {
    let relation = *plan
        .relations
        .iter()
        .find(|(_, d)| !d.indexes.is_empty())
        .unwrap()
        .0;
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let rank = lock.fields[&relation.0].active["rank"];
    let mut store = Store::open(installed::path(dir, 7)).unwrap();
    let indexes = store.indexes(key).unwrap();
    let owner = installed::id(1);
    for start in (1..=size).step_by(256) {
        store
            .write(|w| {
                for n in start..=size.min(start + 255) {
                    let mut id = [0; 32];
                    id[..8].copy_from_slice(&n.to_be_bytes());
                    w.upsert(
                        key,
                        &Row {
                            id,
                            partition: 0,
                            owner,
                            issuer: None,
                            labels: Default::default(),
                            expiry: None,
                            version: 0,
                            occurrence: Some(n.to_be_bytes().to_vec()),
                            fields: [(rank, Value::number(n as f64))].into(),
                            field_labels: Default::default(),
                            reference_labels: Default::default(),
                            visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                        },
                    )?;
                }
                Ok(())
            })
            .unwrap();
    }
    let (&files, fields) = lock
        .fields
        .iter()
        .find(|(_, fields)| fields.active.contains_key("file"))
        .unwrap();
    let files = RelationKey {
        lineage: plan.header.lineage,
        relation: RelationId(files),
    };
    let indexes = store.indexes(files).unwrap();
    let file = Value::Blob(Box::new(commonfabric_core_store::schema::BlobRef {
        space: installed::id(7),
        hash: [33; 32],
        media_type: "image/png".into(),
        size: 10,
        upload: None,
    }));
    store
        .write(|w| {
            w.upsert(
                files,
                &Row {
                    id: [44; 32],
                    partition: 0,
                    owner,
                    issuer: None,
                    labels: Default::default(),
                    expiry: None,
                    version: 0,
                    occurrence: Some(1u64.to_be_bytes().to_vec()),
                    fields: [(fields.active["file"], file.clone())].into(),
                    field_labels: Default::default(),
                    reference_labels: Default::default(),
                    visibility: indexes.iter().map(|&i| (i, 0)).collect(),
                },
            )?;
            Ok(())
        })
        .unwrap();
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
    file
}
