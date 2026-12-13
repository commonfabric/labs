//! Runs the loopback server with bootstrap subjects bound to its actual signers.

use commonfabric_core_exec::client::{self, ConfirmedRow};
use commonfabric_core_ir::{
    identity::{Cause, Id, Partition, mint},
    plan::*,
};
use commonfabric_core_kernel::LabelDictionary;
use commonfabric_core_kernel::{Atom, Label};
use commonfabric_core_server::auth::random_key;
use commonfabric_core_server::{
    HostResult,
    auth::Auth,
    config::{MultiConfig, Registration},
    exec_core::{Bootstrap, ExecSpaceCore},
    http::{HttpConfig, PlanAssets, serve, serve_multi},
    queue::{Space, SpaceConfig},
};
use commonfabric_core_store::{
    binding::{Row, Store},
    labels::LabelStore,
    schema::{RelationKey, Value},
};
use serde_json::Value as Json;
use std::collections::BTreeMap;
use std::{path::PathBuf, sync::Arc, time::Duration};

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
    db.install_plan(&plan)?;
    let identity = db.space_identity()?;
    let lineage = plan.header.lineage;
    let owner = executable_hash(&plan)?.0;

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
                owner: Id::from_bytes(owner),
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
            owner,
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

/// Resolves the configured subjects against this launch's signers.
fn bootstrap(
    config: &mut Json,
    auth: &Auth,
    database: &std::path::Path,
    source: &std::path::Path,
) -> HostResult<Bootstrap> {
    let mut rows = Vec::new();
    let mut extended = Vec::new();
    let entries = config["bootstrap"].get_mut("rows").map(Json::take);
    let entries: Vec<Json> = entries
        .map(serde_json::from_value)
        .transpose()?
        .unwrap_or_default();
    for mut row in entries {
        if let Some(i) = row["subject"].as_u64() {
            row["subject"] = Json::String(
                auth.viewers()
                    .get(i as usize)
                    .ok_or("Unknown viewer")?
                    .clone(),
            );
        }
        if row.get("singleton").is_some() {
            extended.push(row);
        } else {
            rows.push(row);
        }
    }
    config["bootstrap"]["rows"] = Json::Array(rows);
    let seed: Bootstrap = serde_json::from_value(config["bootstrap"].take())?;
    if !extended.is_empty() {
        install(database, source, &extended, &auth.viewers()[0])?;
    }
    Ok(seed)
}

async fn shutdown() {
    tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        .unwrap()
        .recv()
        .await;
}

/// All routes use one signer set and one live root directory.
async fn linked(mut config: Json, auth: Auth) -> HostResult<()> {
    let public = serde_json::from_value(config["static_dir"].take())?;
    let installations = config["installations"].take();
    let mut multi: MultiConfig = serde_json::from_value(serde_json::json!({
        "spaces": [],
        "plans_dir": config["plans_dir"],
        "home_plan_hash": config["home_plan_hash"],
        "home_bootstrap": config["home_bootstrap"],
    }))?;
    for mut entry in installations
        .as_array()
        .ok_or("Missing installations")?
        .iter()
        .cloned()
    {
        let settings = &mut entry["settings"];
        let sqlite_path: PathBuf = serde_json::from_value(settings["database"].take())?;
        let source: PathBuf = serde_json::from_value(settings["plans"][0].take())?;
        let seed = bootstrap(settings, &auth, &sqlite_path, &source)?;
        // The native directory shares one bootstrap across registrations.
        // Input IDs are plan-specific, but row seeds must agree on every route.
        if multi.spaces.is_empty() {
            multi.bootstrap = seed;
        } else {
            if seed.rows != multi.bootstrap.rows || seed.root_owner != multi.bootstrap.root_owner {
                return Err("Linked routes require the same bootstrap rows and root owner".into());
            }
            multi.bootstrap.inputs.extend(seed.inputs);
            for (id, binding) in seed.members {
                if multi
                    .bootstrap
                    .members
                    .get(&id)
                    .is_some_and(|prior| prior != &binding)
                {
                    return Err("Conflicting member bindings".into());
                }
                multi.bootstrap.members.insert(id, binding);
            }
        }
        multi.spaces.push(Registration {
            space_id: serde_json::from_value(settings["space"].take())?,
            plan_hash: serde_json::from_value(entry["root"].take())?,
            libraries: serde_json::from_value(entry["libraries"].take())?,
            sqlite_path,
            deadline: None,
            read_only_export: None,
        });
    }
    let addresses: Vec<_> = auth
        .viewers()
        .into_iter()
        .map(commonfabric_core_ir::identity::home_space)
        .collect();
    std::fs::write(
        multi.plans_dir.join("addresses.json"),
        serde_json::to_vec(&addresses)?,
    )?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    eprintln!(
        "Compiled-row server listening on {}",
        listener.local_addr()?
    );
    serve_multi(listener, public, auth, multi, shutdown()).await
}

#[tokio::main]
async fn main() -> HostResult<()> {
    let mut config: Json = serde_json::from_slice(&std::fs::read(
        std::env::args().next_back().ok_or("Missing config")?,
    )?)?;
    let auth = Auth::new(
        random_key().map_err(std::io::Error::other)?.verifying_key(),
        [],
        2,
        Duration::from_secs(30),
        1024,
    )
    .map_err(std::io::Error::other)?;
    if config.get("installations").is_some() {
        return linked(config, auth).await;
    }
    let paths: Vec<PathBuf> = serde_json::from_value(config["plans"].take())?;
    let libraries: Vec<PathBuf> = serde_json::from_value(config["libraries"].take())?;
    let plans = Arc::new(PlanAssets::with_libraries(&paths, &libraries)?);
    let database = PathBuf::from(config["database"].as_str().ok_or("Missing database")?);
    let seed = bootstrap(&mut config, &auth, &database, &paths[0])?;
    let id = config["space"]
        .as_str()
        .ok_or("Missing space")?
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16))
        .collect::<Result<Vec<_>, _>>()?;
    let space = Space::start(
        SpaceConfig {
            id,
            database,
            limits: Default::default(),
        },
        ExecSpaceCore::new(plans.clone(), auth.principals(), seed),
    )?;
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    eprintln!(
        "Compiled-row server listening on {}",
        listener.local_addr()?
    );
    serve(
        listener,
        HttpConfig {
            plans,
            auth,
            static_dir: serde_json::from_value(config["static_dir"].take())?,
        },
        space,
        shutdown(),
    )
    .await
}
