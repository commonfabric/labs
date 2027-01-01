//! Imports test vectors and their initial rows into a stopped demo directory.

#[path = "../scripts/source-bundle.rs"]
mod source;

use commonfabric_core_server::{
    auth::parse_did,
    exec_core::{Bootstrap, ExecSpaceCore},
    http::PlanAssets,
    queue::SpaceCore,
};
use commonfabric_core_store::{
    binding::{SourceFiles, SourcePlan, Store},
    events::PrincipalId,
};
use std::{io, path::PathBuf, sync::Arc};

use commonfabric_core_exec::client::{self, ConfirmedRow};
use commonfabric_core_ir::{
    identity::{Cause, Id, Partition, SpaceIdentity, mint},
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
        _ if v["instance"].is_array() => {
            Value::Ref(serde_json::from_value(v["instance"].clone()).unwrap())
        }
        _ if v["ref"].is_string() => Value::Ref(ids[v["ref"].as_str().unwrap()]),
        _ if v["enum"].is_u64() => Value::Enum(v["enum"].as_u64().unwrap().try_into().unwrap()),
        _ if v["tag"].is_u64() => Value::Union(
            v["tag"].as_u64().unwrap().try_into().unwrap(),
            Some(Box::new(value(&v["payload"], ids, subject))),
        ),
        _ => Value::Record(fields(v, ids, subject)),
    }
}

// Ordered rows and the member interface for each occurrence share this ID.
fn fixture_row_id(
    identity: &SpaceIdentity,
    owner: Id,
    key: RelationKey,
    ordinal: Option<u64>,
) -> Id {
    let mut site = key.lineage.0;
    site[..4].copy_from_slice(&key.relation.0.to_le_bytes());
    let state = mint(
        identity,
        &Cause::State {
            owner,
            site: SiteId(site),
            partition: Partition::Space,
        },
    );
    match ordinal {
        Some(ordinal) => mint(
            identity,
            &Cause::Occurrence {
                collection: state,
                ingress: 0,
                ordinal,
            },
        ),
        None => state,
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
        let ordinal = (item["singleton"] != true).then_some(index as u64);
        let id = fixture_row_id(&identity, owner, key, ordinal);
        let occurrence = ordinal.map(|n| n.to_be_bytes().to_vec());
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

/// Stores the modules and lock of an imported root, as a save does. The server
/// finds the state of its nested patterns through that lock.
fn install_source(store: &mut Store, plan: &ExecutablePlan, source: &Json) -> HostResult<()> {
    let text = |name: &str| source[name].as_str().ok_or("Missing source field");
    let modules: BTreeMap<String, String> = serde_json::from_value(source["modules"].clone())?;
    let files = SourceFiles {
        entry: text("entry")?.to_owned(),
        modules: modules
            .into_iter()
            .map(|(name, text)| (name, text.into_bytes()))
            .collect(),
        lock: text("lock")?.as_bytes().to_vec(),
    };
    let root = SourcePlan {
        plan,
        entry: &files.entry,
        export: text("export")?,
        debug: None,
    };
    let record = files.record("commonfabric-core-compiler")?;
    store.install_plans_with_source(&[root], &record, Some(&files))?;
    Ok(())
}

/// Uses the native session keys and reviewed binding of the installed room.
/// The wire benchmark supplies only the same draft column as the browser.
fn chat() -> HostResult<()> {
    let (db, source, relation, submit, viewers, history): (
        PathBuf,
        PathBuf,
        u32,
        u32,
        Vec<String>,
        Vec<Json>,
    ) = serde_json::from_reader(io::stdin())?;
    if !history.is_empty() {
        install(&db, &source, &history, &viewers[0])?;
    }
    let plan = decode_executable(&std::fs::read(source)?)?;
    let store = Store::open(db)?;
    let instance = store.read(|s| s.root_instance())?.ok_or("Missing room")?.id;
    let rows: Vec<_> = viewers
        .iter()
        .map(|viewer| {
            let digest = parse_did(viewer).unwrap().digest();
            let partition = u32::from_le_bytes(digest[..4].try_into().unwrap()).max(1);
            let key = client::session_key(*instance.as_bytes(), RelationId(relation), partition);
            commonfabric_core_server::auth::hex(key.id.as_bytes())
        })
        .collect();
    // Delete and reply share this handler. Select a binding for the
    // main composer by its two reviewed constants (erase, inThread).
    let composer = |argument: &EventArgument| {
        matches!(argument, EventArgument::Constant { value } if matches!(
            plan.constants[value.0 as usize],
            Constant::Value { value: Literal::Bool { value: false }, .. }
        ))
    };
    let (node, template, binding) = plan
        .templates
        .values()
        .flat_map(|template| {
            (0..).map_while(move |node| {
                template.reviewed(node).map(|binding| (node, template, binding))
            })
        })
        .find(|(_, _, binding)| {
            matches!(binding.target, EventBindingTarget::Reviewed { handler, .. } if handler.0 == submit)
                && binding.arguments.len() == 2
                && binding.arguments.values().all(composer)
        })
        .ok_or("Missing reviewed room send")?;
    let EventBindingTarget::Reviewed { discloses, .. } = &binding.target else {
        unreachable!()
    };
    // The room's title is the only value that this action discloses. Hole
    // numbers are local to each conditional arm of the same view.
    let holes = discloses.iter().map(|id| id.0).collect::<Vec<_>>();
    let [title] = holes[..] else {
        return Err("Expected the room title disclosure".into());
    };
    let column = template.holes[&HoleId(title)].field.0;
    println!(
        "{}",
        serde_json::json!({
            "rows": rows,
            "send": {
                "template": commonfabric_core_server::auth::hex(&template_hash(template).unwrap()),
                "action": node.to_string(),
                "verb": submit,
            },
            "holes": holes,
            "title": {"view": template.view.0, "column": column},
        })
    );
    store.park()?;
    Ok(())
}

/// Reads what a caller needs to bind a plan's dependencies, inputs and fields.
fn facts(path: PathBuf) -> HostResult<Json> {
    let plan = decode_executable(&std::fs::read(path)?)?;
    let links: Vec<_> = plan
        .sub_plans
        .values()
        .filter_map(|child| match child.target {
            SubPlanTarget::Plan { hash } => Some(commonfabric_core_server::auth::hex(&hash.0)),
            _ => None,
        })
        .collect();
    let mut collections = Vec::new();
    for (id, def) in &plan.inputs {
        if let TypeDef::Reference {
            kind: RefKind::Members { interface },
        } = plan.types[def.ty.0 as usize]
        {
            // A plan that also provides the interface lists it only there.
            let contract = plan
                .interface
                .requires
                .get(&interface)
                .or_else(|| plan.interface.provides.get(&interface));
            let order = contract.and_then(|contract| contract.outputs.keys().next());
            collections.push((id.0, order.map(|order| order.0)));
        }
    }
    let inputs: Vec<_> = plan.inputs.keys().map(|id| id.0).collect();
    let fields: BTreeMap<_, Vec<_>> = plan
        .relations
        .iter()
        .map(|(id, relation)| (id.0, relation.fields.keys().map(|field| field.0).collect()))
        .collect();
    Ok(serde_json::json!({
        "links": links,
        "inputs": inputs,
        "collections": collections,
        "fields": fields,
    }))
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("--modules") {
        let (root, entry): (PathBuf, String) = serde_json::from_reader(io::stdin()).unwrap();
        let source = source::source_bundle(root.join(entry), Some(root)).unwrap();
        println!("{}", source["modules"]);
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--facts") {
        let paths: Vec<PathBuf> = serde_json::from_reader(io::stdin()).unwrap();
        let facts: Vec<_> = paths.into_iter().map(|path| facts(path).unwrap()).collect();
        println!("{}", Json::from(facts));
        return;
    }
    if std::env::args().nth(1).as_deref() == Some("--chat") {
        return chat().unwrap();
    }
    let (path, plans, libraries, viewers, seed, saves, source): (
        PathBuf,
        Vec<PathBuf>,
        Vec<PathBuf>,
        Vec<String>,
        Option<Json>,
        bool,
        Option<Json>,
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
        let mut imported = !plan.interface.requires.is_empty()
            || std::env::args().nth(1).as_deref() == Some("--import");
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
                TypeDef::String => "text",
                TypeDef::Principal => "principal",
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
        if imported || !saves {
            assets.install(&mut store).unwrap();
            if let Some(source) = source {
                install_source(&mut store, &plan, &source).unwrap();
            }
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
