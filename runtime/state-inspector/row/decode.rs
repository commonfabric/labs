//! Decodes a private scratch image with the native store. The store can
//! recover journals on open, so the input backup never enters this process.

use commonfabric_core_exec::space_instance::{PrincipalId, SpaceInstance, Subject, journal_path};
use commonfabric_core_ir::plan::executable_hash;
use commonfabric_core_oplib::text::Text;
use commonfabric_core_store::{
    binding::{Row, Store},
    history::Branch,
    instances::{Binding, Link},
    labels::LabelStore,
    log::{BatchRecord, EventOutcome},
    outbox::{Egress, Reservation},
    schema::Value,
};
use rusqlite::{Connection, OpenFlags};
use serde_json::{Value as Json, json};
use std::{collections::BTreeMap, error::Error};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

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
    let store = Store::open(&path)?;
    let mut space_id = None;
    let mut changes = Vec::new();
    let store = if journal_path(&store).exists() {
        let space = SpaceInstance::open(store, true)?;
        space_id = Some(hex(&space.space_id()));
        let owner = db.query_row(
            "SELECT subject FROM members WHERE role=3 ORDER BY subject LIMIT 1",
            [],
            |r| r.get::<_, [u8; 32]>(0),
        )?;
        for c in space
            .changes(PrincipalId(owner))
            .map_err(|_| "Missing member history")?
        {
            changes.push(json!({"position":c.at,"by":hex(&c.by.0),"cause":format!("{:?}",c.cause),
                "subject":match c.subject {Subject::Everyone=>String::new(),Subject::Principal(id)=>hex(&id.0)},
                "before":c.before.map(|v|v as u8),"role":c.after.map(|v|v as u8)}));
        }
        space.into_store()?
    } else {
        store
    };
    let labels = LabelStore::open(&store)?;
    let mut dictionary = BTreeMap::new();
    for result in db
        .prepare("SELECT id FROM label_dict")?
        .query_map([], |r| r.get::<_, u32>(0))?
    {
        let id = result?;
        dictionary.insert(id, expanded(&labels, id).ok_or("Unknown label class")?);
    }
    let mut plans = BTreeMap::new();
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
        plans.insert(
            hex(&hash.0),
            json!({"lineage":hex(&p.header.lineage.0),"source":source}),
        );
    }
    let mut relations = Vec::new();
    store.reader()?.read(|s| {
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
        Ok(())
    })?;
    let mut batches = Vec::new();
    for item in db
        .prepare("SELECT batch,record FROM batch_log ORDER BY batch")?
        .query_map([], |r| Ok((r.get::<_, u64>(0)?, r.get::<_, Vec<u8>>(1)?)))?
    {
        let (id, bytes) = item?;
        let batch = BatchRecord::decode(&bytes)?;
        if batch.header.batch != id {
            return Err("Mismatched batch number".into());
        }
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
    let mut decoded = BTreeMap::new();
    for (table, column) in [
        ("events", "outcome"),
        ("bindings", "payload"),
        ("overrides", "payload"),
        ("outbox_attempts", "reservation"),
        ("outbox_egress", "outcome"),
    ] {
        if !db
            .prepare("SELECT 1 FROM sqlite_master WHERE type='table' AND name=?")?
            .exists([table])?
        {
            continue;
        }
        for result in db
            .prepare(&format!(
                "SELECT {column} FROM {table} WHERE {column} IS NOT NULL"
            ))?
            .query_map([], |r| r.get::<_, Vec<u8>>(0))?
        {
            let bytes = result?;
            let value = match table {
                "events" => json!(EventOutcome::decode(&bytes)?),
                "bindings" => json!(rmp_serde::from_slice::<Binding>(&bytes)?),
                "overrides" => json!(rmp_serde::from_slice::<Link>(&bytes)?),
                "outbox_attempts" => json!(rmp_serde::from_slice::<Reservation>(&bytes)?),
                _ => json!(rmp_serde::from_slice::<Egress>(&bytes)?),
            };
            decoded.insert(format!("{table}/{}", hex(&bytes)), value);
        }
    }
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
                    record["events"] = json!(branch.events());
                    record["effects"] = json!(branch.effects());
                }
                Err(error) => record["error"] = json!(error.to_string()),
            }
        }
        branches.push(record);
    }
    println!(
        "{}",
        json!({"spaceId":space_id,"changes":changes,"dictionary":dictionary,"plans":plans,"relations":relations,"batches":batches,"decoded":decoded,"branches":branches})
    );
    Ok(())
}
