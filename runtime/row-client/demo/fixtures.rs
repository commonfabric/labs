//! Imports test vectors and their initial rows into a stopped demo directory.

use commonfabric_core_server::{
    auth::parse_did,
    exec_core::{Bootstrap, ExecSpaceCore},
    http::PlanAssets,
    queue::SpaceCore,
};
use commonfabric_core_store::{binding::Store, events::PrincipalId};
use std::{io, path::PathBuf, sync::Arc};

use commonfabric_core_exec::client::{self, ConfirmedRow};
use commonfabric_core_ir::{
    identity::{Cause, Partition, mint},
    plan::*,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::HostResult;
use commonfabric_core_store::{
    binding::Row,
    labels::LabelStore,
    schema::{RelationKey, Value},
};
use serde_json::Value as Json;
use std::collections::BTreeMap;
fn fields(data: &Json, ids: &BTreeMap<String, [u8; 32]>, subject: &str) -> BTreeMap<u32, Value> {
    data.as_object()
        .unwrap()
        .iter()
        .map(|(key, v)| (key.parse().unwrap(), value(v, ids, subject)))
        .collect()
}

fn value(v: &Json, ids: &BTreeMap<String, [u8; 32]>, subject: &str) -> Value {
    match v {
        Json::String(s) => Value::text(&Text::from(s.as_str())),
        Json::Number(n) => Value::number(n.as_f64().unwrap()),
        Json::Bool(b) => Value::Bool(*b),
        Json::Array(a) => Value::Array(a.iter().map(|x| Some(value(x, ids, subject))).collect()),
        _ if v["principal"] == true => Value::Opaque(Text::from(subject).index_key().to_vec()),
        _ if v["ref"].is_string() => Value::Ref(ids[v["ref"].as_str().unwrap()]),
        _ if v["enum"].is_u64() => Value::Enum(v["enum"].as_u64().unwrap().try_into().unwrap()),
        _ if v["tag"].is_u64() => Value::Union(
            v["tag"].as_u64().unwrap().try_into().unwrap(),
            Some(Box::new(value(&v["payload"], ids, subject))),
        ),
        _ => Value::Record(fields(v, ids, subject)),
    }
}

// The development server's bootstrap accepts one row per relation. A fixture
// may also supply ordered occurrences and tagged values under the same plan.
fn install(
    path: &std::path::Path,
    source: &std::path::Path,
    request: &[Json],
    subject: &str,
) -> HostResult<()> {
    let plan = decode_executable(&std::fs::read(source)?)?;
    let mut db = Store::open(path)?;

    let identity = db.space_identity()?;
    let lineage = plan.header.lineage;
    let owner = db
        .reader()?
        .read(|s| s.root_instance())?
        .ok_or("Missing fixture root")?
        .id;

    let mut labels = LabelStore::open(&db)?;
    let private = labels.write(&mut db, |tx| {
        tx.intern_class(Label::default())?;
        tx.intern_class(Label {
            confidentiality: vec![vec![Atom::User(subject.to_owned())]],
            ..Default::default()
        })
    })?;
    let mut ids = BTreeMap::new();
    let mut rows = Vec::new();
    for (index, item) in request.iter().enumerate() {
        let relation = RelationId(item["relation"].as_u64().unwrap().try_into()?);
        let key = RelationKey { lineage, relation };
        let mut site = lineage.0;
        site[..4].copy_from_slice(&relation.0.to_le_bytes());
        let state = mint(
            &identity,
            &Cause::State {
                owner,
                site: SiteId(site),
                partition: Partition::Space,
            },
        );
        let ordinal = index as u64;
        let mut id = state;
        let mut occurrence = None;
        if item["singleton"] != true {
            id = mint(
                &identity,
                &Cause::Occurrence {
                    collection: state,
                    ingress: 0,
                    ordinal,
                },
            );
            occurrence = Some(ordinal.to_be_bytes().to_vec());
        }
        if let Some(name) = item["id"].as_str() {
            assert!(ids.insert(name.to_owned(), *id.as_bytes()).is_none());
        }
        let class = if item["private"] == true { private } else { 0 };
        let fields = fields(&item["fields"], &ids, subject);
        let mut row = Row {
            id: *id.as_bytes(),
            partition: 0,
            owner: *owner.as_bytes(),
            issuer: None,
            expiry: None,
            version: 0,
            occurrence,
            labels: Default::default(),
            reference_labels: Default::default(),
            field_labels: fields.keys().map(|&f| (f, class)).collect(),
            fields,
            visibility: db.indexes(key)?.into_iter().map(|i| (i, class)).collect(),
        };
        row.labels.existence = class;
        rows.push((key, row));
    }
    let mut dictionary = LabelDictionary::new();
    let user = dictionary.intern(Label {
        confidentiality: vec![vec![Atom::User(subject.to_owned())]],
        ..Default::default()
    })?;
    client::update_rows(
        &mut Default::default(),
        &Default::default(),
        &plan,
        rows.iter()
            .map(|(key, row)| ConfirmedRow {
                relation: key.relation,
                row: row.clone().into(),
            })
            .collect(),
        &[(private, user)].into(),
        &dictionary.public(),
        &rows
            .iter()
            .map(|(key, row)| (row.id, key.relation))
            .collect(),
    )
    .map_err(|e| format!("Invalid typed fixture {e:?}"))?;
    labels.write(&mut db, |tx| {
        for (key, row) in &rows {
            tx.upsert_row(*key, row)?;
        }
        Ok(())
    })?;

    Ok(())
}

/// Materializes a fresh branch in an offline, disposable engine database.
/// Keep the current membership and policy catalog. The engine applies its
/// normal per-viewer release checks to these labeled rows.
fn preview(path: PathBuf, actor: String, id: u64) -> HostResult<()> {
    use commonfabric_core_store::{history::Branch, log::rebuild_at_batch};

    let mut db = Store::open(path)?;
    let actor = PrincipalId(parse_did(&actor).ok_or("Invalid principal")?.digest());
    let branch = Branch::open(&db, actor, id)?;
    if !branch.events().is_empty() {
        return Err("Expected a fresh preview".into());
    }
    let (upserts, deletes) = db.reader()?.read(|snapshot| {
        let base = rebuild_at_batch(
            snapshot,
            branch.generation(),
            branch.base_batch(),
            &snapshot.relations(),
        )?;
        let mut upserts = Vec::new();
        let mut deletes = Vec::new();
        for (key, mut rows) in base {
            for row in snapshot.scan_relation(key)? {
                match rows.remove(&row.id) {
                    None => deletes.push((key, row.id)),
                    Some(old) if old != row => upserts.push((key, old)),
                    _ => {}
                }
            }
            upserts.extend(rows.into_values().map(|row| (key, row)));
        }
        Ok((upserts, deletes))
    })?;
    let mut labels = LabelStore::open(&db)?;
    apply_preview_deletes(&mut labels, &mut db, &deletes)?;
    apply_preview_upserts(&mut labels, &mut db, &upserts)?;
    db.park()?;
    Ok(())
}

/// Applies preview row deletions in bounded transactions inside the WAL budget.
fn apply_preview_deletes(
    labels: &mut LabelStore,
    db: &mut Store,
    deletes: &[(RelationKey, commonfabric_core_store::image::RowId)],
) -> HostResult<()> {
    use commonfabric_core_store::{binding::Error as BindingError, labels::Error as LabelError};

    for chunk in deletes.chunks(256) {
        match labels.write(db, |tx| {
            for (key, id) in chunk {
                tx.delete_row(*key, id)?;
            }
            Ok(())
        }) {
            Ok(()) => {}
            Err(LabelError::Binding(BindingError::WalBudgetExceeded)) if chunk.len() > 1 => {
                let (left, right) = chunk.split_at(chunk.len() / 2);
                apply_preview_deletes(labels, db, left)?;
                apply_preview_deletes(labels, db, right)?;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

/// Applies preview row upserts in bounded transactions inside the WAL budget.
fn apply_preview_upserts(
    labels: &mut LabelStore,
    db: &mut Store,
    upserts: &[(RelationKey, Row)],
) -> HostResult<()> {
    use commonfabric_core_store::{binding::Error as BindingError, labels::Error as LabelError};

    for chunk in upserts.chunks(256) {
        match labels.write(db, |tx| {
            for (key, row) in chunk {
                tx.upsert_row(*key, row)?;
            }
            Ok(())
        }) {
            Ok(()) => {}
            Err(LabelError::Binding(BindingError::WalBudgetExceeded)) if chunk.len() > 1 => {
                let (left, right) = chunk.split_at(chunk.len() / 2);
                apply_preview_upserts(labels, db, left)?;
                apply_preview_upserts(labels, db, right)?;
            }
            Err(err) => return Err(err.into()),
        }
    }
    Ok(())
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--preview") {
        let (path, actor, id): (PathBuf, String, String) =
            serde_json::from_reader(io::stdin()).unwrap();
        return preview(path, actor, id.parse().unwrap()).unwrap();
    }
    let (path, plans, libraries, viewers, seed, has_source): (
        PathBuf,
        Vec<PathBuf>,
        Vec<PathBuf>,
        Vec<String>,
        Option<Json>,
        bool,
    ) = serde_json::from_reader(io::stdin()).unwrap();
    let seed = seed.map(|mut value| {
        if let Some(rows) = value.get_mut("rows").and_then(Json::as_array_mut) {
            let (extended, ordinary): (Vec<Json>, Vec<Json>) = std::mem::take(rows)
                .into_iter()
                .partition(|r| r.get("singleton").is_some());
            if !extended.is_empty() {
                install(&path, &plans[0], &extended, &viewers[0]).unwrap();
            }
            *rows = ordinary;
        }
        serde_json::from_value::<Bootstrap>(value).unwrap()
    });
    let mut store = Store::open(path).unwrap();
    let assets = Arc::new(PlanAssets::with_libraries(&plans, &libraries).unwrap());
    if let Some(seed) = seed {
        let members = viewers
            .iter()
            .map(|v| PrincipalId(parse_did(v).unwrap().digest()))
            .collect();
        let mut core = ExecSpaceCore::new(assets, members, seed);
        core.open(&mut store).unwrap();
    } else {
        use commonfabric_core_ir::plan::{InputKind, TypeDef};
        let mut inputs = Vec::new();
        let plan = decode_executable(&std::fs::read(&plans[0]).unwrap()).unwrap();
        let mut imported = !plan.interface.requires.is_empty();
        for (id, def) in &plan.inputs {
            if def.wish.is_some() || def.default.is_some() || !matches!(def.kind, InputKind::Value)
            {
                continue;
            }
            let ty = match plan.types[def.ty.0 as usize] {
                TypeDef::Optional { value } => value,
                _ => def.ty,
            };
            let kind = match &plan.types[ty.0 as usize] {
                TypeDef::String | TypeDef::Principal => "text",
                TypeDef::Bool => "bool",
                TypeDef::Number => "number",
                TypeDef::Int | TypeDef::Time | TypeDef::Date => "int",
                // The reserved input codec cannot express an absent
                // optional reference. Import this vector while stopped.
                _ => {
                    imported = true;
                    continue;
                }
            };
            inputs.push((id.0, kind));
        }
        if imported || !has_source {
            assets.install(&mut store).unwrap();
        }
        if imported {
            let lineage = plan.header.lineage;
            let root = commonfabric_core_store::instances::Instance {
                id: store.configured_instance(lineage).unwrap(),
                lineage,
                plan: executable_hash(&plan).unwrap(),
                owner: None,
            };
            store
                .write(|w| {
                    w.initialize_root(Some(PrincipalId(parse_did(&viewers[0]).unwrap().digest())))?;
                    w.install_root_candidate(root)?;
                    w.set_root(Some(root.id))
                })
                .unwrap();
            println!("null");
        } else {
            println!("{}", serde_json::to_string(&inputs).unwrap());
        }
    }
    store.park().unwrap();
}
