//! Offline FOLLOW-30 checks. Publication proofs and deployment proofs have
//! independent trust roots. An unavailable source leaves the check incomplete.

use super::{
    Connection, Json, MlDsa65Did as Did, OpenFlags, Result, Store, hex, json, sections::position,
};
use commonfabric_core_exec::upgrade::{
    PublishedGeneration,
    follow::{Difference, Reach, reach},
    record_writer_changes,
    succession::AdmittedBy,
};
use commonfabric_core_identity::releases::{
    Action, Hash, SignedStatement, Statement, verify_statement,
};
use commonfabric_core_ir::plan::{LineageId, PlanHash, decode_hashed_executable};
use commonfabric_core_store::binding;
use commonfabric_core_store::space::follow::{Audience, Follow, Origin, Settings, Status, Target};
use commonfabric_core_store::space::writer_audit::{WriterChanges, WriterGrant};
use commonfabric_core_verify::upgrade::writer_changes;
use std::collections::{BTreeMap, BTreeSet};

fn did(id: Hash) -> String {
    Did::from_digest(id).to_string()
}

struct Release {
    plan: Hash,
    publisher: Hash,
    digest: Hash,
    valid: bool,
}

#[derive(Default)]
struct Publications {
    sources: BTreeSet<Hash>,
    releases: BTreeMap<(Hash, Hash, u64), Release>,
    heads: BTreeMap<(Hash, Hash), Hash>,
}

fn action(a: &Action) -> Json {
    match a {
        Action::Release {
            plan,
            subplans,
            lock,
            bundle,
            revision,
            base,
            issued_at_ms,
        } => {
            json!({"kind":"release","plan":hex(plan),"subplans":subplans.iter().map(|h|hex(h)).collect::<Vec<_>>(),
            "lock":hex(lock),"bundle":bundle.map(|h|hex(&h)),"revision":position(*revision),"base":position(*base),"issuedAtMs":position(*issued_at_ms)})
        }
        Action::Retract {
            target,
            reason,
            issued_at_ms,
        } => {
            json!({"kind":"retract","target":position(*target),"reason":reason,"issuedAtMs":position(*issued_at_ms)})
        }
        Action::Deprecate { note, replacement } => {
            json!({"kind":"deprecate","note":note,"replacement":replacement.as_ref().map(|r|
            json!({"sourceSpace":r.source_space.as_str(),"lineage":hex(&r.lineage),"map":r.map.as_ref().map(|m|
            json!({"publisher":m.publisher.as_str(),"number":position(m.number),"sinks":m.sinks,"verbs":m.verbs}))}))})
        }
        Action::HandOver { successor } => {
            json!({"kind":"hand-over","successor":successor.as_str()})
        }
    }
}

impl Publications {
    fn read(&mut self, store: &Store, space: Option<Hash>, report: &mut Json) -> Result<()> {
        self.sources.extend(space);
        let mut publications = vec![];
        let mut statements = vec![];
        for publication in store.list_publications()? {
            let lineage = publication.lineage;
            let mut previous = None;
            let mut valid = true;
            let mut head = None;
            let mut last = None;
            let mut deprecated = false;
            for entry in store.list_release_statements(lineage)? {
                let mut item = json!({"lineage":hex(&lineage),"recordedAtMs":entry.recorded_at_ms,"valid":false});
                let Ok(signed) = SignedStatement::decode(&entry.bytes) else {
                    valid = false;
                    statements.push(item);
                    continue;
                };
                let Statement::Publication(p) = &signed.statement else {
                    valid = false;
                    statements.push(item);
                    continue;
                };
                valid &= space == Some(p.source_space.digest())
                    && p.lineage == lineage
                    && u64::try_from(entry.recorded_at_ms).is_ok_and(|time| {
                        verify_statement(&signed, previous.as_ref(), &p.publisher, time).is_ok()
                    });
                let digest = signed.digest()?;
                item["valid"] = json!(valid);
                item["action"] = action(&p.action);
                item["publisher"] = json!(p.publisher.as_str());
                item["sourceSpace"] = json!(p.source_space.as_str());
                item["number"] = position(p.number);
                item["digest"] = json!(hex(&digest));
                item["previous"] = json!(p.previous.map(|h| hex(&h)));
                statements.push(item);
                head = Some(p.next_publisher().digest());
                if let Action::Release { plan, .. } = p.action {
                    last = Some((p.number, plan));
                    self.releases.insert(
                        (space.unwrap_or_default(), lineage, p.number),
                        Release {
                            plan,
                            publisher: p.publisher.digest(),
                            digest,
                            valid,
                        },
                    );
                }
                deprecated |= matches!(p.action, Action::Deprecate { .. });
                previous = Some(signed);
            }
            valid &= head == Some(publication.publisher.0)
                && last == Some((publication.number, publication.plan.0))
                && deprecated == publication.deprecated;
            if valid && let Some(space) = space {
                self.heads.insert((space, lineage), publication.publisher.0);
            }
            publications.push(json!({"lineage":hex(&lineage),"publisher":did(publication.publisher.0),
                "number":position(publication.number),"plan":hex(&publication.plan.0),"deprecated":publication.deprecated,
                "audience":if publication.audience == Audience::Everyone {"everyone"} else {"members"},"valid":valid}));
        }
        report["publications"] = json!(publications);
        report["releaseStatements"] = json!(statements);
        Ok(())
    }
}

fn terms(origin: Origin, settings: Settings, status: Status, members: &Json) -> Json {
    let owner = hex(&origin.owner.0);
    let role = members
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["subject"] == owner)
        .map(|r| &r["role"]);
    json!({"owner":did(origin.owner.0),"ownerRole":role,"delegate":origin.delegate.map(|d|did(d.0)),
        "position":position(origin.position),"recordedAtMs":origin.recorded_at_ms,
        "mode":format!("{:?}",settings.mode).to_lowercase(),"holdMs":position(settings.hold_ms),
        "keepsSource":settings.keeps_source,"status":if status==Status::Active {"active"} else {"unfollowed"}})
}

fn follows(store: &Store, publications: &Publications, report: &mut Json) -> Result<Vec<Follow>> {
    let follows = store.list_follows()?;
    let mut rows = vec![];
    for f in &follows {
        let t = f.target;
        let mut row = terms(f.origin, f.settings, f.status, &report["members"]);
        row["followId"] = json!(hex(&f.follow_id));
        row["lineage"] = json!(hex(&t.lineage));
        row["publisher"] = json!(did(t.publisher.0));
        row["sourceSpace"] = json!(did(t.source_space));
        row["installedNumber"] = position(f.installed_number);
        row["installedDigest"] = json!(f.installed_digest.map(|h| hex(&h)));
        row["replacementApplied"] = json!(f.replacement_applied);
        if let Some(publisher) = publications.heads.get(&(t.source_space, t.lineage)) {
            row["holds"] = json!(f.holds(commonfabric_core_store::events::PrincipalId(*publisher)));
            if f.status == Status::Active && *publisher != t.publisher.0 {
                row["status"] = json!("suspended");
            }
        }
        rows.push(row);
    }
    report["follows"] = json!(rows);
    let mut standing = vec![];
    for f in store.list_standing_follows()? {
        let mut row = terms(f.origin, f.settings, f.status, &report["members"]);
        row["publisher"] = json!(f.scope.publisher.map(|p| did(p.0)));
        row["sourceSpace"] = json!(f.scope.source_space.map(did));
        standing.push(row);
    }
    report["standingFollows"] = json!(standing);
    Ok(follows)
}

// Check the store's contiguous log before consulting each upgrade's active
// issuer. Keep one identifier per lineage even for a long installation history.
fn holding(db: &Connection, store: &Store, follows: &[Follow]) -> Result<BTreeMap<u64, Hash>> {
    store.follow_history()?;
    let by_id: BTreeMap<_, _> = follows.iter().map(|f| (f.follow_id, f)).collect();
    let mut active = BTreeMap::new();
    let mut at = BTreeMap::new();
    let mut stmt = db.prepare(
        "SELECT sequence,change,follow_id FROM follow_log
        LEFT JOIN upgrade_records USING(sequence) ORDER BY sequence",
    )?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        if let Some(id) = row.get::<_, Option<Hash>>(2)? {
            if let Some(f) = by_id.get(&id)
                && active.get(&f.target.lineage) == Some(&id)
            {
                at.insert(row.get(0)?, id);
            }
        } else if let Some(bytes) = row.get::<_, Option<Vec<u8>>>(1)? {
            let change: Json = rmp_serde::from_slice(&bytes)?;
            if let Some(event) = change.get("Follow") {
                let (id, origin, target, settings): (Hash, Origin, Target, Settings) =
                    serde_json::from_value(event.clone())?;
                active.remove(&target.lineage);
                if by_id.get(&id).is_some_and(|f| {
                    f.origin == origin && f.target == target && f.settings == settings
                }) {
                    active.insert(target.lineage, id);
                }
            } else if let Some(value) = change.get("Withdraw") {
                active.remove(&serde_json::from_value::<Hash>(value.clone())?);
            }
        }
    }
    Ok(at)
}

// A replacement records the original follow's decision, its paired
// follow and the first signed installation in consecutive log entries.
fn replacement_origin(
    db: &Connection,
    sequence: u64,
    id: &Hash,
    follows: &BTreeMap<Hash, &Follow>,
) -> Result<bool> {
    if sequence < 3 {
        return Ok(false);
    }
    let change = |at: u64| -> Result<Json> {
        let bytes: Vec<u8> = db.query_row(
            "SELECT change FROM follow_log WHERE sequence=?",
            [at],
            |row| row.get(0),
        )?;
        Ok(rmp_serde::from_slice(&bytes)?)
    };
    let original: Hash = serde_json::from_value(change(sequence - 2)?["Replacement"].clone())?;
    let created: Hash = serde_json::from_value(change(sequence - 1)?["Follow"][0].clone())?;
    Ok(created == *id
        && follows.get(&original).is_some_and(|f| {
            f.replacement_applied
                && f.origin.owner == follows[id].origin.owner
                && f.settings == follows[id].settings
                && f.target.lineage != follows[id].target.lineage
        }))
}

fn difference(diff: &Difference) -> Json {
    let items = |r: &Reach| {
        r.0.iter()
            .map(|(k, v)| json!({"item":format!("{k:?}"),"declaration":hex(v)}))
            .collect::<Vec<_>>()
    };
    json!({"added":items(&diff.added),"removed":items(&diff.removed),
        "changed":diff.changed.iter().map(|(k,(before,after))|
        json!({"item":format!("{k:?}"),"before":hex(before),"after":hex(after)})).collect::<Vec<_>>()})
}

fn release_admission(applied: Option<bool>) -> &'static str {
    match applied {
        Some(true) => "owner",
        Some(false) => "follow",
        None => "unknown",
    }
}

fn binding(writer: &WriterGrant) -> Json {
    match writer {
        WriterGrant::Handler(id) => json!({"handler":id,"gesture":false}),
        WriterGrant::Reviewed(id) => json!({"handler":id,"gesture":true}),
        WriterGrant::Paired {
            handler,
            action,
            surface,
            integrity,
        } => json!({
            "handler":handler,"gesture":true,"action":action,
            "surface":surface,"eventIntegrity":integrity
        }),
    }
}

fn changes(WriterChanges::V1(edits): &WriterChanges) -> Vec<Json> {
    edits
        .iter()
        .map(|edit| {
            json!({"relation":edit.relation,"field":edit.field,
        "before":edit.before.iter().map(binding).collect::<Vec<_>>(),
        "after":edit.after.iter().map(binding).collect::<Vec<_>>()})
        })
        .collect()
}

/// A malformed retained plan leaves its update unverifiable. Propagate
/// storage failures so an unreadable database cannot appear complete.
pub(super) fn retained(result: binding::Result<Option<Vec<u8>>>) -> Result<Option<Vec<u8>>> {
    match result {
        Err(binding::Error::Format(_)) => Ok(None),
        other => Ok(other?),
    }
}

/// A source worker has no directory session or release links.
pub fn worker_updates(
    store: &Store,
    links: &mut BTreeMap<(Hash, Hash), Vec<Json>>,
) -> Result<Vec<Json>> {
    let mut rows = Vec::new();
    for (saved, approval) in
        commonfabric_core_exec::space_instance::SpaceInstance::worker_approvals(store)?
    {
        let changes = changes(&approval.changes);
        let entries = links
            .entry((saved.lineage.0, saved.plan_hash.0))
            .or_default();
        // Source history coalesces adjacent saves of one executable.
        // Keep the writer transition that installed it on the link.
        if approval.prior == Some(saved.plan_hash.0)
            && let Some(entry) = entries.last_mut()
        {
            entry["revision"] = position(saved.revision);
        } else {
            entries.push(json!({"writerChanges":changes, "revision":position(saved.revision)}));
        }
        if let Some(prior) = approval.prior
            && !changes.is_empty()
        {
            rows.push(
                json!({"lineage":hex(&saved.lineage.0),"revision":position(saved.revision),
                "batch":position(saved.position),"owner":did(saved.actor.0),
                "priorPlan":hex(&prior),"plan":hex(&saved.plan_hash.0),"admittedBy":"owner",
                "changes":changes,"recorded":true}),
            );
        }
    }
    Ok(rows)
}

/// Prefer the admission record. Only legacy installations need plan
/// reconstruction, which can change with the verifier's classification.
pub fn writer_updates(
    space: &commonfabric_core_exec::space_instance::SpaceInstance,
    actor: commonfabric_core_store::events::PrincipalId,
) -> Result<Vec<Json>> {
    let releases = commonfabric_core_exec::space_instance::following::release_links(space.store())?
        .into_iter()
        .map(|link| (link.batch, link))
        .collect::<BTreeMap<_, _>>();
    let history = if releases.is_empty() {
        None
    } else {
        Some(space.store().follow_history()?)
    };
    let admissions = history
        .iter()
        .flat_map(|h| h.admissions())
        .map(|a| (a.record, a))
        .collect::<BTreeMap<_, _>>();
    let read = |hash: PlanHash| -> Result<_> {
        let Some(bytes) = retained(space.executable_bytes(hash))? else {
            return Ok(None);
        };
        Ok(decode_hashed_executable(&bytes)
            .ok()
            .filter(|(_, actual)| *actual == hash)
            .map(|(plan, _)| plan))
    };
    let mut immediate = space
        .store()
        .admin_changes(0)?
        .into_iter()
        .filter_map(|(batch, _, change)| match change {
            commonfabric_core_store::space::AdminChange::Install {
                writer_changes: Some(changes),
                ..
            } => Some((batch, changes)),
            _ => None,
        })
        .collect::<BTreeMap<_, _>>();
    let mut updates = Vec::new();
    for (prior, saved) in space
        .installations(actor)
        .map_err(|_| "Missing installation history")?
    {
        let release = releases.get(&saved.position);
        let mut item = json!({"lineage":hex(&saved.lineage.0),"revision":position(saved.revision),
            "batch":position(saved.position),"owner":did(saved.actor.0),
            "priorPlan":hex(&prior.0),"plan":hex(&saved.plan_hash.0),"admittedBy":"owner"});
        if saved.actor == commonfabric_core_store::history::HOST {
            item["admittedBy"] = json!("server");
            item["owner"] = Json::Null;
        } else if let Some(link) = release {
            item["admittedBy"] = json!(release_admission(link.owner_applied));
            item["recordDigest"] = json!(hex(&link.record));
            // For a follow the saved actor is the issuer. Only a link
            // without an admission mode leaves the owner unknown.
            if link.owner_applied.is_none() {
                item["owner"] = Json::Null;
            }
        }
        let recorded = if let Some(link) = release {
            if let Some(record) = admissions.get(&link.record) {
                item["admissionRevision"] = position(record.revision);
                if record.actor != saved.actor
                    || Some(record.owner_applied) != link.owner_applied
                    || link.plan != saved.plan_hash.0
                    || link.prior != prior.0
                {
                    return Err("Inconsistent release admission".into());
                }
                Some(record.changes.clone())
            } else {
                None
            }
        } else if let Some(record) = space
            .save_approval(actor, saved)
            .map_err(|_| "Invalid saved writer changes")?
        {
            if record.prior != Some(prior.0) {
                return Err("Inconsistent save approval".into());
            }
            item["admissionRevision"] = position(record.revision);
            Some(record.changes)
        } else {
            immediate.remove(&saved.position)
        };
        item["recorded"] = json!(recorded.is_some());
        let edits = if let Some(edits) = recorded {
            edits
        } else {
            let (Some(before), Some(after)) = (read(prior)?, read(saved.plan_hash)?) else {
                item["error"] = json!("Missing or invalid retained executable");
                updates.push(item);
                continue;
            };
            record_writer_changes(&writer_changes(&before, &after))
        };
        let changes = changes(&edits);
        if !changes.is_empty() {
            item["changes"] = json!(changes);
            updates.push(item);
        }
    }
    Ok(updates)
}

type Plans = BTreeMap<Hash, (Hash, Reach)>;

// An upgrade may refer to an executable retained in an earlier generation.
// Only a plan whose canonical bytes hash to its lookup key can supply reach.
fn read_plans(db: &Connection, wanted: &BTreeSet<Hash>, plans: &mut Plans) -> Result<()> {
    let mut stmt = db.prepare("SELECT hash, executable FROM plans")?;
    let mut rows = stmt.query([])?;
    while let Some(row) = rows.next()? {
        let key: Hash = row.get(0)?;
        if wanted.contains(&key)
            && !plans.contains_key(&key)
            && let Ok((plan, hash)) = decode_hashed_executable(&row.get::<_, Vec<u8>>(1)?)
            && hash.0 == key
        {
            plans.insert(key, (plan.header.lineage.0, reach(&plan)?));
        }
    }
    Ok(())
}

fn succession(db: &Connection, store: &Store, report: &mut Json) -> Result<Plans> {
    let mut plans = Plans::new();
    let links = report["succession"].as_array_mut().unwrap();
    for link in links.iter_mut().filter(|l| l["admittedBy"].is_null()) {
        link["admittedBy"] = json!("owner");
    }
    if !db
        .prepare("SELECT 1 FROM sqlite_schema WHERE type='table' AND name='owner_state'")?
        .exists([])?
    {
        return Ok(plans);
    }
    let mut heads = db.prepare(
        "SELECT DISTINCT lineage FROM owner_state
         WHERE site=lineage AND partition=? ORDER BY lineage",
    )?;
    let mut generations = Vec::new();
    let mut wanted = BTreeSet::new();
    for entry in heads.query_map([b"CF/upgrade/head/1".as_slice()], |r| r.get::<_, Hash>(0))? {
        let lineage = entry?;
        // A standalone cutover leaves the layout in the home store. The
        // published generation identifies the executable that runs now.
        let chain = PublishedGeneration::open(store, LineageId(lineage))
            .and_then(|published| Ok((published.succession_chain()?, published)));
        let Ok((chain, published)) = chain else {
            generations.push(json!({"lineage":hex(&lineage),"hash":null,"revision":null,
                "execution":{"executable":null,"reason":"Missing or invalid upgrade generation"}}));
            links.push(json!({"lineage":hex(&lineage),"valid":false,"error":"Missing or invalid upgrade generation"}));
            continue;
        };
        let execution = super::execution(LineageId(lineage), published.hash(), |hash| {
            published.plan_bytes(hash)
        })?;
        generations.push(
            json!({"lineage":hex(&lineage),"hash":hex(&published.hash().0),
            "revision":position(chain.len() as u64 + 1),"execution":execution}),
        );
        for link in chain {
            if link.batch_position == 0 {
                continue;
            }
            if matches!(link.admitted_by, AdmittedBy::Follow { .. }) {
                wanted.insert(link.plan.0);
                wanted.insert(link.replaced.0);
            }
            let mut row = json!({"lineage":hex(&lineage),"plan":hex(&link.plan.0),"priorPlan":hex(&link.replaced.0),
                "sameBundle":link.same_bundle,"bundle":link.bundle_hash.map(|h|hex(&h)),"batchPosition":position(link.batch_position)});
            row["writerChanges"] = json!(link.writer_changes.as_ref().map(changes));
            match link.admitted_by {
                AdmittedBy::Owner(owner) => {
                    row["admittedBy"] = json!("owner");
                    row["owner"] = json!(owner.map(|p| did(p.0)));
                }
                AdmittedBy::Follow {
                    follow_id,
                    number,
                    release_digest,
                    record_digest,
                } => {
                    row["admittedBy"] = json!("follow");
                    row["followId"] = json!(hex(&follow_id));
                    row["number"] = position(number);
                    row["releaseDigest"] = json!(hex(&release_digest));
                    row["recordDigest"] = json!(hex(&record_digest));
                }
            }
            links.push(row);
        }
    }
    let revisions = report["revisions"].as_array_mut().unwrap();
    for head in generations {
        revisions.retain(|row| row["lineage"] != head["lineage"]);
        revisions.push(head);
    }
    if wanted.is_empty() {
        return Ok(plans);
    }
    read_plans(db, &wanted, &mut plans)?;
    let path = store.path();
    let prefix = format!("{}.upgrade-", path.file_name().unwrap().to_string_lossy());
    for entry in std::fs::read_dir(path.parent().unwrap())? {
        let entry = entry?;
        let rows = entry.path().join("rows");
        if !entry.file_name().to_string_lossy().starts_with(&prefix) || !rows.is_file() {
            continue;
        }
        let db = Connection::open_with_flags(rows, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        read_plans(&db, &wanted, &mut plans)?;
    }
    Ok(plans)
}

pub fn inspect(
    db: &Connection,
    store: &mut Store,
    space: Option<Hash>,
    server: Option<Did>,
    source: Option<String>,
    report: &mut Json,
) -> Result<()> {
    let mut publications = Publications::default();
    publications.read(store, space, report)?;
    if let Some(path) = source {
        let db = Connection::open_with_flags(&path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        super::sections::prepare(&db, &path)?;
        let source = Store::open(path)?;
        let id = source
            .space_genesis()?
            .ok_or("Missing publication source identity")?
            .space_id;
        if Some(id) == space {
            return Err("Expected a separate source space".into());
        }
        publications.read(&source, Some(id), &mut json!({}))?;
    }
    let follows = follows(store, &publications, report)?;
    let mut plans = succession(db, store, report)?;
    let mut directory = BTreeMap::new();
    let installs = store
        .admin_changes(0)?
        .into_iter()
        .filter_map(|(batch, actor, change)| {
            if let commonfabric_core_store::space::AdminChange::Install { lineage, plan, .. } =
                change
            {
                Some((batch, (lineage, plan, actor)))
            } else {
                None
            }
        })
        .collect::<BTreeMap<_, _>>();
    let mut wanted = BTreeSet::new();
    for link in commonfabric_core_exec::space_instance::following::release_links(store)? {
        if let Some(&(lineage, plan, actor)) = installs.get(&link.batch)
            && link.plan == plan
        {
            wanted.extend([plan, link.prior]);
            directory.insert(hex(&link.record), (lineage, actor, link));
        }
    }
    if !wanted.is_empty() {
        read_plans(db, &wanted, &mut plans)?;
        for hash in wanted {
            if let Some(bytes) = retained(
                commonfabric_core_exec::space_instance::following::release_bytes(
                    store,
                    PlanHash(hash),
                ),
            )? && let Ok((plan, actual)) = decode_hashed_executable(&bytes)
                && actual.0 == hash
            {
                plans.insert(hash, (plan.header.lineage.0, reach(&plan)?));
            }
        }
    }
    let history = holding(db, store, &follows);
    report["followHistoryValid"] = json!(history.is_ok());
    let active = history.unwrap_or_default();
    let mut records = vec![];
    let mut by_digest = BTreeMap::new();
    let by_id: BTreeMap<_, _> = follows.iter().map(|f| (f.follow_id, f)).collect();
    let mut stmt = db.prepare(
        "SELECT sequence,follow_id,number,statement FROM upgrade_records ORDER BY sequence",
    )?;
    let mut rows = stmt.query([])?;
    let mut installed = BTreeMap::new();
    while let Some(row) = rows.next()? {
        let sequence: u64 = row.get(0)?;
        let id: Hash = row.get(1)?;
        let number = u64::from_be_bytes(row.get(2)?);
        let mut item = json!({"sequence":position(sequence),"followId":hex(&id),"number":position(number),"valid":false});
        let Ok(signed) = SignedStatement::decode(&row.get::<_, Vec<u8>>(3)?) else {
            item["error"] = json!("Malformed upgrade record");
            records.push(item);
            continue;
        };
        let Statement::Upgrade(u) = &signed.statement else {
            item["error"] = json!("Expected an upgrade record");
            records.push(item);
            continue;
        };
        let digest = hex(&signed.digest()?);
        let signature =
            verify_statement(&signed, None, server.as_ref().unwrap_or(&u.server), 0).is_ok();
        by_digest.insert(digest.clone(), records.len());
        if let Some((lineage, actor, link)) = directory.get(&digest) {
            report["succession"].as_array_mut().unwrap().push(json!({
                "lineage":hex(lineage),"plan":hex(&link.plan),"priorPlan":hex(&link.prior),
                "batchPosition":position(link.position),"recordDigest":digest,
                "admittedBy":release_admission(link.owner_applied),"owner":link.owner_applied.map(|_|did(actor.0)),
                "followId":hex(&id),"number":position(number),"releaseDigest":hex(&u.release_digest)
            }));
        }
        let f = by_id.get(&id);
        let prior = installed.insert(id, (number, u.release_digest, u.position));
        let held = f.is_some_and(|f| {
            active.get(&sequence) == Some(&id)
                && (f.origin.position < u.position
                    || f.origin.position == u.position
                        && prior.is_none()
                        && directory.contains_key(&digest)
                        && replacement_origin(db, sequence, &id, &by_id).unwrap_or(false))
                && f.origin.owner.0 == u.owner.digest()
                && f.target.publisher.0 == u.publisher.digest()
                && f.target.lineage == u.lineage
                && id == u.follow_id
                && Some(u.space.digest()) == space
                && u.number == number
                && number <= f.installed_number
                && (number != f.installed_number || Some(u.release_digest) == f.installed_digest)
                && prior.is_none_or(|(last, _, at)| last < number && at < u.position)
        });
        let release = f.and_then(|f| {
            publications
                .releases
                .get(&(f.target.source_space, u.lineage, number))
        });
        let released = f
            .filter(|f| publications.sources.contains(&f.target.source_space))
            .map(|_| {
                release.is_some_and(|r| {
                    r.valid
                        && r.digest == u.release_digest
                        && r.plan == u.new_plan
                        && r.publisher == u.publisher.digest()
                })
            });
        let empty = Reach::default();
        let before = if u.prior_plan == [0; 32] {
            Some(&empty)
        } else {
            plans
                .get(&u.prior_plan)
                .filter(|(l, _)| *l == u.lineage)
                .map(|(_, r)| r)
        };
        let diff = Difference::decode(&u.difference);
        let matches = plans.get(&u.new_plan).is_some_and(|(lineage, after)| {
            *lineage == u.lineage
                && after.encode() == u.reach
                && before.is_some_and(|r| r.difference(after).encode() == u.difference)
        });
        let valid = if !signature || !held || !matches || released == Some(false) {
            Some(false)
        } else if server.is_none() || released.is_none() {
            None
        } else {
            Some(true)
        };
        records.push(json!({
            "sequence": position(sequence),
            "followId": hex(&id),
            "number": position(number),
            "position": position(u.position),
            "recordDigest": digest,
            "server": u.server.as_str(),
            "space": u.space.as_str(),
            "owner": u.owner.as_str(),
            "publisher": u.publisher.as_str(),
            "lineage": hex(&u.lineage),
            "priorPlan": hex(&u.prior_plan),
            "plan": hex(&u.new_plan),
            "releaseDigest": hex(&u.release_digest),
            "signatureValid": signature,
            "serverPinned": server.is_some(),
            "followHeld": held,
            "releaseValid": released,
            "reachValid": matches,
            "difference": diff.as_ref().map(difference),
            "successionMatches": false,
            "valid": valid,
        }));
    }
    for (f, row) in follows
        .iter()
        .zip(report["follows"].as_array_mut().unwrap())
    {
        row["installedRecordMatches"] = json!(match installed.get(&f.follow_id) {
            None => f.installed_number == 0 && f.installed_digest.is_none(),
            Some((n, d, _)) => *n == f.installed_number && Some(*d) == f.installed_digest,
        });
    }
    for link in report["succession"].as_array_mut().unwrap() {
        if link["recordDigest"].is_null() {
            continue;
        }
        link["valid"] = json!(false);
        let Some(index) = link["recordDigest"].as_str().and_then(|d| by_digest.get(d)) else {
            continue;
        };
        let record = &mut records[*index];
        if record["position"] == link["batchPosition"]
            && [
                "followId",
                "number",
                "releaseDigest",
                "lineage",
                "priorPlan",
                "plan",
            ]
            .iter()
            .all(|&k| record[k] == link[k])
        {
            record["successionMatches"] = json!(true);
            link["valid"] = record["valid"].clone();
        }
    }
    // A detached signature cannot establish a cutover in this space.
    for record in &mut records {
        if record["successionMatches"] != true {
            record["valid"] = json!(false);
        }
    }
    report["upgradeRecords"] = json!(records);
    Ok(())
}
