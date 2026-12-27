//! Decodes a private scratch image with the native store. The store can
//! recover journals on open, so the input backup never enters this process.

use commonfabric_core_exec::space_instance::{PrincipalId, SpaceInstance, Subject};
use commonfabric_core_ir::plan::{
    PlanHash, SubPlanTarget, decode_hashed_executable, executable_hash,
};
use commonfabric_core_oplib::text::Text;
use commonfabric_core_store::{
    binding::{Row, Store},
    history::{Branch, HOST},
    instances::{Binding, Link},
    labels::LabelStore,
    log::{EventOutcome, read_batch},
    outbox::{Egress, Reservation},
    schema::Value,
};
use commonfabric_core_verify::InstalledPlan;
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value as Json, json};
use std::{collections::BTreeMap, error::Error};

mod following;
mod sections;
use commonfabric_core_identity::MlDsa65Did;

type Result<T> = std::result::Result<T, Box<dyn Error>>;

// Visit only executable references. A bundle can also contain unused
// declarations whose admission has no bearing on the active root.
fn execution(
    lineage: commonfabric_core_ir::plan::LineageId,
    root: PlanHash,
    read: impl Fn(PlanHash) -> commonfabric_core_store::binding::Result<Option<Vec<u8>>>,
) -> Result<Json> {
    let mut stack = vec![(root, None::<Vec<u8>>)];
    let mut checked = BTreeMap::new();
    while let Some((hash, pending)) = stack.pop() {
        if checked.contains_key(&hash) {
            continue;
        }
        if let Some(bytes) = pending {
            let dependencies = checked.values().collect::<Vec<_>>();
            match InstalledPlan::install_with_imports(&bytes, hash, &dependencies) {
                Ok(plan) => {
                    checked.insert(hash, plan);
                }
                Err(reason) => {
                    return Ok(
                        json!({"executable":false,"plan":hex(&hash.0),"reason":reason.to_string()}),
                    );
                }
            }
            continue;
        }
        let Some(bytes) = following::retained(read(hash))? else {
            return Ok(
                json!({"executable":null,"plan":hex(&hash.0),"reason":"Missing retained plan"}),
            );
        };
        let Ok((plan, actual)) = decode_hashed_executable(&bytes) else {
            return Ok(
                json!({"executable":false,"plan":hex(&hash.0),"reason":"Invalid executable"}),
            );
        };
        if actual != hash {
            return Ok(json!({"executable":false,"plan":hex(&hash.0),"reason":"Hash mismatch"}));
        }
        if hash == root && plan.header.lineage != lineage {
            return Ok(
                json!({"executable":false,"plan":hex(&hash.0),"reason":"Wrong root lineage"}),
            );
        }
        stack.push((hash, Some(bytes)));
        for sub in plan.sub_plans.values() {
            if let SubPlanTarget::Plan { hash } = sub.target {
                stack.push((hash, None));
            }
        }
    }
    Ok(json!({"executable":true}))
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn expanded(labels: &LabelStore, id: u32) -> Option<Json> {
    let shape = labels.class_shape(id)?;
    Some(
        json!({"confidentiality":shape.confidentiality(),"integrity":shape.integrity(),
        "exchangeUnits":shape.exchange_units().iter().map(|unit|unit.components()).collect::<Vec<_>>() }),
    )
}

fn row(r: Row, labels: &LabelStore) -> Json {
    let class = |id| json!({"id":id,"label":expanded(labels,id)});
    let fields = r
        .fields
        .iter()
        .map(|(id, v)| {
            let shown = match v {
                Value::Text(bytes) => Text::from_index_key(bytes)
                    .ok()
                    .and_then(|t| String::from_utf16(&t.to_utf16()).ok())
                    .map(Json::String),
                Value::Int(n) => Some(json!(n.to_string())),
                Value::Bool(b) => Some(json!(b)),
                Value::Number(bits) => {
                    serde_json::Number::from_f64(f64::from_bits(*bits)).map(Json::Number)
                }
                Value::Ref(id) => Some(json!({"ref":hex(id)})),
                _ => None,
            };
            (id.to_string(), shown.unwrap_or_else(|| json!(v)))
        })
        .collect::<BTreeMap<_, _>>();
    let columns = r
        .field_labels
        .iter()
        .map(|(id, c)| (*id, class(*c)))
        .collect::<BTreeMap<_, _>>();
    let references = r.reference_labels.iter().map(|(id,c)|(*id,json!({
        "link":class(c.link),"supplier":class(c.supplier),"requirement":class(c.requirement)
    }))).collect::<BTreeMap<_,_>>();
    json!({"id":hex(&r.id),"partition":r.partition,"owner":hex(&r.owner),
        "issuer":r.issuer.map(|v|hex(&v)), "version":r.version,"expiry":r.expiry,
        "fields":fields,"fieldLabels":columns,"referenceLabels":references,
        "labels":{"declared":class(r.labels.declared),"derived":class(r.labels.derived),
        "integrity":class(r.labels.integrity),"existence":class(r.labels.existence),"link":class(r.labels.link)}})
}

fn main() -> Result<()> {
    let path = std::env::args().nth(1).ok_or("Missing scratch file")?;
    let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
    sections::prepare(&db, &path)?;
    let store = Store::open(&path)?;
    let mut space_id = db
        .prepare("SELECT v FROM meta WHERE k='space_id'")?
        .query_map([], |r| r.get::<_, [u8; 32]>(0))?
        .next()
        .transpose()?;
    let mut changes = Vec::new();
    let mut versions = Vec::new();
    let writer_updates;
    let mut worker_links = BTreeMap::new();
    // Who installed each upgrade: the server, or a person.
    let mut installers = BTreeMap::<_, Vec<bool>>::new();
    let mut creators = BTreeMap::new();
    let mut active = None;
    let store = if store.space_genesis()?.is_some() {
        let space = SpaceInstance::open(store, true)?;
        space_id = Some(space.space_id());
        let owner = db.query_row(
            "SELECT subject FROM members WHERE role=3 ORDER BY subject LIMIT 1",
            [],
            |r| r.get::<_, [u8; 32]>(0),
        )?;
        for c in space
            .changes(PrincipalId(owner))
            .map_err(|_| "Missing member history")?
        {
            changes.push(json!({"position":c.at,"by":c.by.map(|by|hex(&by.0)),"cause":format!("{:?}",c.cause),
                "subject":match c.subject {Subject::Everyone=>String::new(),Subject::Principal(id)=>hex(&id.0)},
                "before":c.before.map(|v|v as u8),"role":c.after.map(|v|v as u8)}));
        }
        let actor = PrincipalId(owner);
        writer_updates = following::writer_updates(&space, actor)?;
        // Source history has one entry for adjacent saves of the same
        // plan. A follow has its own log, so a server compile of a release
        // can be the first source entry of its lineage.
        let mut latest = BTreeMap::new();
        for (saved, _) in SpaceInstance::worker_approvals(space.store())? {
            let lineage = saved.lineage.0;
            let plan = saved.plan_hash.0;
            let version = (lineage, plan, saved.bundle_id);
            let previous = latest.insert(lineage, version);
            if previous == Some(version) {
                continue;
            }
            // record_install replaces the bundle in place when a source
            // edit keeps the executable. Only that occurrence changes.
            if let Some(prior) = previous.filter(|(_, old, _)| *old == plan) {
                installers.get_mut(&prior).and_then(Vec::pop);
            }
            installers
                .entry(version)
                .or_default()
                .push(saved.actor == HOST);
        }
        for item in space
            .lineages(actor)
            .map_err(|_| "Missing lineage history")?
        {
            // The last try of the server to compile this plan again.
            let recompile = space.recompile(item.lineage)?;
            let recompile = recompile.map(
                |last| json!({"build":last.build,"starts":last.starts,"refused":last.refused}),
            );
            versions.push(json!({"lineage":hex(&item.lineage.0),"hash":hex(&item.plan_hash.0),"revision":item.revision,"recompile":recompile,"execution":execution(item.lineage, item.plan_hash, |hash| space.executable_bytes(hash))?}));
        }
        for item in space
            .instances(actor)
            .map_err(|_| "Missing instance history")?
        {
            creators.insert(
                hex(item.instance_id.as_bytes()),
                (hex(&item.created_by.0), item.created_at_position),
            );
        }
        active = space.branches(actor).ok();
        space.into_store()?
    } else {
        writer_updates = following::worker_updates(&store, &mut worker_links)?;
        store
    };
    let mut store = store;
    let labels = LabelStore::open(&store)?;
    let mut dictionary = BTreeMap::new();
    for result in db
        .prepare("SELECT id FROM label_dict")?
        .query_map([], |r| r.get::<_, u32>(0))?
    {
        let id = result?;
        dictionary.insert(id, expanded(&labels, id).ok_or("Unknown label class")?);
    }
    let mut plans = Vec::new();
    let mut sources = Vec::new();
    let mut modules = Vec::new();
    let mut history = BTreeMap::new();
    for p in store.retained_plans()? {
        let hash = executable_hash(&p)?;
        let source = store.source_bundle(hash)?.map(|source| {
            let files = source.files.map(|files| {
                json!({"entry":files.entry,
                "modules":files.modules,"lock":files.lock})
            });
            json!({"bundleHash":hex(&source.bundle_hash),"entry":source.entry,
                "compilerVersion":source.compiler_version,"export":source.export,
                "bytes":source.bytes,"files":files})
        });
        let lineage = hex(&p.header.lineage.0);
        if !history.contains_key(&lineage) {
            // Match the latest occurrences first. A legacy prefix can
            // include the same executable as a later accepted install.
            let mut versions = store
                .source_history(hash)?
                .into_iter()
                .enumerate()
                .rev()
                .map(|(position, (plan, bundle))| {
                    let record = worker_links
                        .get_mut(&(p.header.lineage.0, plan.0))
                        .and_then(Vec::pop);
                    let mut entry = json!({"lineage":lineage, "position":position,
                        "plan":hex(&plan.0),"bundle":hex(&bundle), "writerChanges":null});
                    let version = (p.header.lineage.0, plan.0, Some(bundle));
                    if installers.get_mut(&version).and_then(Vec::pop) == Some(true) {
                        entry["admittedBy"] = json!("server");
                    }
                    if let Some(record) = record {
                        entry["writerChanges"] = record["writerChanges"].clone();
                        entry["revision"] = record["revision"].clone();
                    }
                    entry
                })
                .collect::<Vec<_>>();
            versions.reverse();
            history.insert(lineage.clone(), versions);
        }
        let key = hex(&hash.0);
        if let Some(record) = &source {
            sources.push(json!({"plan":key,"bundle":record["bundleHash"],"entry":record["entry"],"compilerVersion":record["compilerVersion"],"export":record["export"],"bytes":record["bytes"]}));
            if let Some(files) = record["files"]["modules"].as_object() {
                for (path, bytes) in files {
                    modules.push(json!({"plan":key,"path":path,"bytes":bytes}));
                }
            }
        }
        let bundle = source.as_ref().map(|s| &s["bundleHash"]);
        plans.push(json!({"hash":key,"bundle_hash":bundle,"lineage":lineage,"source":source}));
    }
    let batch_ids: Vec<u64> = db
        .prepare("SELECT batch FROM batch_log ORDER BY batch")?
        .query_map([], |r| r.get::<_, u64>(0))?
        .collect::<rusqlite::Result<_>>()?;
    let mut relations = Vec::new();
    let mut batches = Vec::new();
    let (head, floor) = store.reader()?.read(|s| {
        for k in s.relations() {
            let mut rows = s.scan_relation(k)?;
            rows.sort_by_key(|r| r.id);
            let values = rows
                .into_iter()
                .map(|r| row(r, &labels))
                .collect::<Vec<_>>();
            relations.push(json!({"lineage":hex(&k.lineage.0),"relation":k.relation.0,
                "count":values.len(),"rows":values}));
        }
        let head = s.image_positions()?;
        for &id in &batch_ids {
            let batch = read_batch(s, head.generation, id)?.ok_or(
                commonfabric_core_store::binding::Error::Format("Missing batch record"),
            )?;
            let events = batch
                .events
                .iter()
                .map(|e| {
                    json!({"ingress":e.ingress,"principal":hex(&e.principal),
                "target":hex(&e.target),"planHash":hex(&e.plan_hash),"admittedAtMs":e.admitted_at_ms,
                "arguments":e.arguments,"outcome":e.outcome})
                })
                .collect::<Vec<_>>();
            batches.push(json!({"batch":id,"header":batch.header,"events":events,
                "priorValueCount":batch.prior_rows.len(),"planeRecords":batch.plane_records,"remoteBasis":batch.remote_basis}));
        }
        Ok((head, commonfabric_core_store::log::history_floor(s)?))
    })?;
    // Branch::open replays the overlay against its retained base. A branch
    // outside retained history still has an identity and a recorded base.
    let mut branches = Vec::new();
    for entry in db
        .prepare("SELECT k,v FROM meta WHERE k GLOB 'branch/*/0000000000000000' ORDER BY k")?
        .query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Vec<u8>>(1)?))
        })?
    {
        let (key, bytes) = entry?;
        let value: Json = rmp_serde::from_slice(&bytes)?;
        let id = u64::from_str_radix(key.split('/').nth(1).ok_or("Missing branch ID")?, 16)?;
        let actor = db
            .prepare("SELECT subject FROM members WHERE role=3 ORDER BY subject LIMIT 1")?
            .query_map([], |r| r.get::<_, [u8; 32]>(0))?
            .next()
            .transpose()?;
        let mut record = json!({"id":id.to_string(),"entry":value});
        if let Some(actor) = actor {
            match Branch::open(&store, PrincipalId(actor), id) {
                Ok(branch) => {
                    record["baseBatch"] = json!(branch.base_batch());
                    record["generation"] = json!(branch.generation());
                    record["events"] = json!(
                        branch
                            .events()
                            .iter()
                            .map(|e| &e.logged)
                            .collect::<Vec<_>>()
                    );
                    record["effects"] = json!(branch.effects());
                }
                Err(error) => record["error"] = json!(error.to_string()),
            }
        }
        if let Some(entries) = &active {
            record["active"] = json!(entries.iter().any(|b| b.branch_id == id));
        }
        branches.push(record);
    }
    let mut report = json!({"space":space_id.map(|id|MlDsa65Did::from_digest(id).as_str().to_owned()),
        "memberChanges":changes,"dictionary":dictionary,"plans":plans,"relations":relations,"batchLog":batches,
        "branches":branches,"sources":sources,"modules":modules,
        "writerUpdates":writer_updates,"succession":history.values().flatten().collect::<Vec<_>>()});
    sections::read(&db, &mut report)?;
    report["batchHead"] = sections::position(head.batch);
    report["generation"] = sections::position(head.generation);
    report["historyFloor"] = sections::position(floor);
    for instance in report["instances"].as_array_mut().unwrap() {
        if let Some((by, at)) = instance["id"].as_str().and_then(|id| creators.get(id)) {
            instance["createdBy"] = json!(by);
            instance["createdAtPosition"] = json!(at);
        }
    }
    let revisions = report["revisions"].as_array_mut().unwrap();
    for version in versions {
        revisions.retain(|v| v["lineage"] != version["lineage"]);
        revisions.push(version);
    }
    for (lineage, versions) in history {
        if !revisions.iter().any(|v| v["lineage"] == lineage) {
            for entry in versions {
                let revision = entry
                    .get("revision")
                    .cloned()
                    .unwrap_or_else(|| json!(entry["position"].as_u64().unwrap() + 1));
                revisions.push(json!({"lineage":lineage,"revision":revision,"hash":entry["plan"]}));
            }
        }
    }
    let server = std::env::args()
        .nth(2)
        .filter(|s| !s.is_empty())
        .map(|s| s.parse())
        .transpose()?;
    following::inspect(
        &db,
        &mut store,
        space_id,
        server,
        std::env::args().nth(3),
        &mut report,
    )?;
    println!("{report}");
    Ok(())
}
