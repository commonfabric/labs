//! A staged release carries its verified executable, the complete signed
//! prefix, and the lock and optional files selected by the follow.

use super::*;
use crate::{
    exec_core::{PatternSpace, UpgradeOffer},
    interconnect::GateRefusal,
};
use api::{Apply, Event, Stage, State, Target};
use commonfabric_core_compiler::PlanLock;
use commonfabric_core_exec::space_instance::SpaceInstance;
use commonfabric_core_exec::{
    roles::SpaceRoles,
    upgrade::follow::{self, Occasion, Publication, reach},
};
use commonfabric_core_ir::{
    bundle::{SourceBundle, SourceManifest},
    plan::ExecutablePlan,
};
use commonfabric_core_store::schema::outcome::{Disposition, Outcome, ReasonClass};
use commonfabric_core_verify::{
    PlanRejection,
    upgrade::{LockUpgradeInput, UpgradeCheckInput, verify_upgrade},
};
use exchange::Source;

/// An explicit apply can outlive a delegation during compilation or
/// migration. The session registry checks expiry and revocation at use.
#[derive(Clone, Copy)]
pub(super) struct OwnerApply<'a> {
    pub event: Event<'a>,
    pub peer: &'a crate::directory::Peer,
}

impl<'a> OwnerApply<'a> {
    fn current(self) -> Event<'a> {
        Event {
            permitted: self.event.permitted
                && self.peer.active()
                && self.peer.permits_follow("apply", api::Verb::Apply),
            ..self.event
        }
    }
}

fn release_admission(
    record: Hash,
    revision: u64,
    follow: Follow,
    owner: Option<OwnerApply<'_>>,
    changes: &[commonfabric_core_verify::upgrade::SchemaChange],
) -> commonfabric_core_store::space::follow::ReleaseAdmission {
    commonfabric_core_store::space::follow::ReleaseAdmission {
        record,
        revision,
        actor: owner.map_or(follow.origin.owner, |o| o.peer.session.principal),
        owner_applied: owner.is_some(),
        provenance: owner.and_then(|o| o.peer.provenance()),
        changes: commonfabric_core_exec::upgrade::record_writer_changes(changes),
    }
}

struct Release {
    number: u64,
    time: u64,
    plan: Hash,
    lock: Hash,
    imports: Vec<Hash>,
    bundle: Option<Hash>,
    base: u64,
    digest: Hash,
    publisher: Hash,
}

struct History {
    publication: Publication,
    releases: Vec<Release>,
    retracted: BTreeSet<u64>,
    publisher: Hash,
    deprecation: Option<Vec<u8>>,
}

mod migration;
pub(super) use migration::Destination;
mod replacement;
mod replay;
pub(super) use replay::{lacks_releases, retain_recompiled};

impl History {
    fn read(records: &[RecordedStatement], key: Key) -> Option<Self> {
        let publication = commonfabric_core_exec::verify_publication!(records)?;
        let mut history = Self {
            publication,
            releases: vec![],
            retracted: BTreeSet::new(),
            publisher: [0; 32],
            deprecation: None,
        };
        for record in records {
            let signed = SignedStatement::decode_stored(&record.bytes).ok()?;
            let digest = signed.digest().ok()?;
            let Statement::Publication(p) = signed.statement else {
                return None;
            };
            if p.lineage != key.lineage || p.source_space.digest() != key.source {
                return None;
            }
            history.publisher = p.next_publisher().digest();
            match p.action {
                Action::Release {
                    plan,
                    lock,
                    subplans,
                    bundle,
                    base,
                    ..
                } => history.releases.push(Release {
                    number: p.number,
                    time: record.recorded_at_ms.try_into().ok()?,
                    plan,
                    lock,
                    imports: subplans,
                    bundle,
                    base,
                    digest,
                    publisher: p.publisher.digest(),
                }),
                Action::Retract { target, .. } => {
                    history.retracted.insert(target);
                }
                Action::Deprecate { .. } => history.deprecation = Some(record.bytes.clone()),
                Action::HandOver { .. } => {}
            }
        }
        Some(history)
    }

    fn observation(&self, f: Follow) -> Stage {
        let digest = self
            .releases
            .iter()
            .find(|r| r.number == f.installed_number)
            .map(|r| r.digest);
        Stage {
            publisher: PrincipalId(self.publisher),
            observed_digest: digest,
            state: State::Current,
            number: None,
            changes: None,
            difference: None,
            deprecation: self.deprecation.clone(),
            refusal: None,
        }
    }

    fn target(&self, f: Follow, number: Option<u64>) -> Option<&Release> {
        let stage = self.observation(f);
        if !f.holds(stage.publisher) || f.conflicts(stage.observed_digest) {
            return None;
        }
        self.releases.iter().rev().find(|r| {
            number.is_none_or(|n| r.number == n)
                && r.publisher == f.target.publisher.0
                && r.number > f.installed_number
                && r.base <= f.installed_number
                && !self.retracted.contains(&r.number)
        })
    }
}

struct Material {
    plan: Arc<InstalledPlan>,
    lock: Vec<u8>,
    imports: Vec<(Hash, Vec<u8>)>,
    bundle: Option<SourceBundle>,
    /// The first rejection of an import or the plan itself, if any.
    admission: Result<(), PlanRejection>,
}

impl Material {
    fn fetch(
        service: &Service,
        source: &Source<'_>,
        release: &Release,
        keep: bool,
    ) -> Option<Self> {
        let mut imports = vec![];
        let mut checked: Vec<Arc<InstalledPlan>> = vec![];
        for hash in release.imports.iter().chain([&release.plan]) {
            let bytes = source.read(*hash)?;
            let mut cache = service.plans.lock().unwrap();
            let plan = match cache.get(hash) {
                Some(p) => p.clone(),
                None => {
                    let dependencies = checked.iter().map(Arc::as_ref).collect::<Vec<_>>();
                    let plan = Arc::new(
                        InstalledPlan::install_with_imports(&bytes, PlanHash(*hash), &dependencies)
                            .ok()?,
                    );
                    cache.insert(*hash, plan.clone());
                    plan
                }
            };
            checked.push(plan);
            if *hash != release.plan {
                imports.push((*hash, bytes));
            }
        }
        let admission = checked.iter().try_for_each(|p| p.verified().admit_new());
        let plan = checked.pop()?;
        let lock = source.read(release.lock)?;
        let bundle = if let Some(id) = release.bundle.filter(|_| keep) {
            let manifest = SourceManifest::decode(&source.read(id)?).ok()?;
            if manifest.lock_hash != Some(release.lock) {
                return None;
            }
            let modules = manifest
                .modules
                .into_iter()
                .map(|(path, h)| {
                    Some((
                        path.clone(),
                        commonfabric_core_ir::bundle::source_text(&path, &source.read(h)?).ok()?,
                    ))
                })
                .collect::<Option<_>>()?;
            let bundle = SourceBundle {
                entry: manifest.entry,
                modules,
                lock: Some(lock.clone()),
                debug_hash: None,
            };
            if bundle.hash().ok()?.0 != id {
                return None;
            }
            Some(bundle)
        } else {
            None
        };
        Some(Self {
            plan,
            lock,
            imports,
            bundle,
            admission,
        })
    }
}

impl Material {
    /// Returns the plan for a space whose lineage runs the plan `running`. A
    /// plan that only a space already holding it may keep is refused unless
    /// the release changes nothing about it.
    fn plan_after(&self, running: Option<PlanHash>) -> HostResult<&InstalledPlan> {
        if let Err(reason) = self.admission
            && running != Some(self.plan.verified().hash())
        {
            return Err(match reason {
                PlanRejection::InvalidTemplate => {
                    "The release uses an element or attribute that a new plan may not use".into()
                }
                PlanRejection::InvalidBinding => {
                    "The release has a response handler with state or effects".into()
                }
                other => other.into(),
            });
        }
        Ok(&self.plan)
    }
}

struct Prepared<'a> {
    history: &'a History,
    source: &'a Source<'a>,
    release: &'a Release,
    material: Material,
    follow: Follow,
    revision: u64,
}

fn lock(bytes: &[u8]) -> HostResult<PlanLock> {
    PlanLock::parse(std::str::from_utf8(bytes)?).map_err(|_| "Invalid release lock".into())
}

struct Prior {
    plan: ExecutablePlan,
    hash: PlanHash,
    imports: Vec<(PlanHash, ExecutablePlan)>,
}

/// This build cannot compare any release with the running plan. That says
/// nothing about the release, which a later build can install.
#[derive(Debug)]
struct Predecessor(PlanHash, String);

impl std::fmt::Display for Predecessor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let Self(hash, reason) = self;
        write!(
            f,
            "Cannot compare with plan {} ({reason})",
            crate::auth::hex(&hash.0)
        )
    }
}

impl std::error::Error for Predecessor {}

impl Prior {
    fn schema(&self) -> HostResult<commonfabric_core_verify::PlanSchema<'_>> {
        commonfabric_core_verify::PlanSchema::stored_bundle(&self.plan, self.hash, &self.imports)
            .map_err(|e| Predecessor(self.hash, e.to_string()).into())
    }
}

fn prior(core: &SpaceInstance, lineage: LineageId) -> HostResult<Option<Prior>> {
    let Some(saved) = core.running(lineage) else {
        return Ok(None);
    };
    let bytes = core
        .executable_bytes(saved.plan_hash)?
        .ok_or("Missing prior executable")?;
    let plan = commonfabric_core_ir::plan::decode_executable(&bytes)
        .map_err(|e| Predecessor(saved.plan_hash, e.to_string()))?;
    if plan.header.lineage != lineage {
        return Err("Wrong prior lineage".into());
    }
    Ok(Some(Prior {
        imports: core
            .schema_imports(saved, &plan)
            .map_err(|e| Predecessor(saved.plan_hash, e.to_string()))?,
        plan,
        hash: saved.plan_hash,
    }))
}

impl Prepared<'_> {
    fn rehearse(
        &self,
        live: &mut Live,
        id: u64,
        event: Event<'_>,
        arguments: &[u8],
        input: &UpgradeCheckInput<'_>,
    ) -> HostResult<Outcome> {
        use commonfabric_core_store::{
            events::EventTarget,
            log::{EventOutcome, LoggedArgument},
            schema::{
                Value,
                outcome::{Positions, Shown},
            },
            sequencer::{EventOverlay, QueuedEvent},
        };
        let actor = event.session.principal;
        let view = live
            .core
            .branches(actor)
            .map_err(|_| "Not a branch owner")?
            .into_iter()
            .find(|v| v.branch_id == id)
            .ok_or("Unknown branch")?;
        let image =
            crate::directory::branch::Image::load(live, view).map_err(|_| "Unknown image")?;
        let current = image.version(LineageId(self.follow.target.lineage));
        if current.map_or(0, |v| v.revision) != self.revision
            || current.is_some_and(|v| PlanHash(v.hash) != input.current.hash())
        {
            return Err("Stale rehearsal".into());
        }
        if !commonfabric_core_exec::upgrade::rehearsal_bindings_fit(
            &live.core,
            view.base_batch,
            &image.removed,
            input,
            |lineage| image.version(lineage).map(|v| v.binding_plan()),
        )? {
            return Err("guard: incompatible branch binding".into());
        }
        let ingress = live.core.branch_ingress(actor)?;
        let target = EventTarget {
            instance: live.instance,
            handler: api::Verb::Apply as u32,
            owning_row: None,
        };
        let position = view.event_count as u64 + 1;
        let receipt = Outcome {
            not_kept: vec![],
            observation: None,
            event: Some(event.key.to_vec()),
            request: None,
            generation: live.generation,
            disposition: Disposition::Committed {
                positions: Positions {
                    space: position,
                    user: None,
                },
                minted: vec![],
                result: Shown::Value(Value::Unit),
            },
        };
        let arguments = [
            commonfabric_core_ir::plan::encode_executable(
                self.material.plan.verified().executable(),
            )?,
            self.material.lock.clone(),
            exchange::encode(&self.source.records),
            arguments.to_vec(),
            self.release.digest.to_vec(),
            // Replay checks this marker against the branch proof to detect a missing chain.
            vec![event.session.acts_for.into()],
        ]
        .into_iter()
        .chain(self.material.imports.iter().map(|(_, bytes)| bytes.clone()))
        .map(|value| LoggedArgument { value, label: 0 })
        .collect();
        let queued = QueuedEvent {
            ingress,
            principal: actor.0,
            target: target.encode(),
            retry_key: None,
            arguments,
            plan_hash: self.release.plan,
            evidence: None,
            admitted_at_ms: event.now_ms,
            random_seed: [0; 32],
            provenance: None,
        };
        let overlay = EventOverlay::new(EventOutcome::Invocation {
            receipt: Box::new(receipt),
            applied: true,
        });
        live.core
            .branch_event(event.session, id, queued, overlay)
            .map_err(|_| "Branch apply failed")?;
        Ok(*live
            .core
            .branch_receipt(actor, id, target, event.key)
            .map_err(|_| "Missing branch")?
            .ok_or("Missing branch receipt")?)
    }

    fn install(
        &self,
        dir: &Shared,
        dest: &mut Destination<'_>,
        view: &mut Stage,
        owner: Option<OwnerApply<'_>>,
        branch: Option<(u64, &[u8])>,
    ) -> HostResult<Option<Outcome>> {
        let core = dest.core()?;
        let f = self.follow;
        let lineage = LineageId(f.target.lineage);
        let current = core.running(lineage).map_or(0, |v| v.revision);
        let at = Occasion {
            space: core.space_id(),
            staged_revision: self.revision,
            current_revision: current,
            now_ms: now(),
        };
        if at.now_ms >= self.source.expires || current != self.revision {
            let newer = current != self.revision;
            return Err(migration::Restage { newer }.into());
        }
        let old = prior(core, lineage)?;
        let before = old.as_ref().map(Prior::schema).transpose()?;
        let running = old.as_ref().map(|prior| prior.hash);
        let plan = self.material.plan_after(running)?.verified();
        if plan.header.lineage != lineage {
            return Err("Wrong release lineage".into());
        }
        let prior_reach = before
            .as_ref()
            .map(|p| reach(p))
            .transpose()?
            .unwrap_or_default();
        view.difference = Some(prior_reach.difference(&reach(&plan)?).encode());
        let next_lock = lock(&self.material.lock)?;
        let old_lock = core
            .lineage_lock(lineage)?
            .map(|bytes| lock(&bytes))
            .transpose()?;
        if old.is_some() && old_lock.is_none() {
            return Err("Missing prior lock".into());
        }
        let candidate = next_lock
            .upgrade_snapshot()
            .map_err(|_| "Invalid candidate lock")?;
        let previous = old_lock
            .as_ref()
            .map(PlanLock::upgrade_snapshot)
            .transpose()
            .map_err(|_| "Invalid prior lock")?;
        let input = UpgradeCheckInput::new(
            before.as_ref().unwrap_or(&plan),
            &plan,
            LockUpgradeInput {
                current: previous.as_ref().unwrap_or(&candidate),
                candidate: &candidate,
            },
        );
        let changes = verify_upgrade(&input)
            .map_err(|e| format!("guard: {e:?}"))?
            .changes;
        view.changes = Some(format!("{changes:?}").into_bytes());
        let number = self.release.number;
        let hold = self.release.time.saturating_add(f.settings.hold_ms);
        if owner.is_none() && (f.settings.mode == api::Mode::Review || now() < hold) {
            view.state = if f.settings.mode == api::Mode::Review {
                State::Staged
            } else {
                State::Waiting
            };
            return Ok(None);
        }
        let hashes = self
            .release
            .imports
            .iter()
            .copied()
            .map(PlanHash)
            .collect::<Vec<_>>();
        let material = follow::Material {
            plan: &plan,
            subplans: &hashes,
            lock: &self.material.lock,
            bundle: self.material.bundle.as_ref().and(self.release.bundle),
        };
        let publication = &self.history.publication;
        let proof = if owner.is_some() {
            publication.for_owner(f, at, before.as_ref(), material, number)
        } else {
            publication.admit(f, at, before.as_ref(), material)
        }
        .ok_or("guard: release admission")?;
        let space = PatternSpace {
            id: at.space,
            roles: SpaceRoles::new(core.store().members()),
        };
        let (actor, offer) = match owner {
            None => (proof.actor(), UpgradeOffer::Follow(&proof)),
            Some(owner) => (
                owner.event.session.principal,
                UpgradeOffer::Direct(Some(plan.hash())),
            ),
        };
        space
            .decide(actor, Some(lineage), offer)
            .map_err(|_| "policy: release refused")?;
        if let (Some((id, arguments)), Some(owner)) = (branch, owner) {
            let event = owner.current();
            if !event.permitted {
                return Err("policy: release refused".into());
            }
            return self
                .rehearse(dest.live()?, id, event, arguments, &input)
                .map(Some);
        }
        let migration = dest.migrate(dir, f, current, &input, Some(self.source))?;
        let core = dest.core()?;
        let key = &dir.following.runtime().key;
        let cutover = api::Cutover {
            previous: before.as_ref(),
            migration,
            number,
            replacement: None,
            plan: &plan,
            imports: &self.material.imports,
            lock: &self.material.lock,
            bundle: self.material.bundle.as_ref(),
            follow: f,
            ingress: proof.ingress(),
            now_ms: at.now_ms as i64,
            input: replay::encode(&self.source.records, &self.material)?,
            restored_position: None,
            restored_admission: None,
        };
        replay::retain(dir, f.follow_id, proof.digest(), &cutover.input)?;
        let receipt = core.cutover_release(
            cutover,
            owner.map(|o| (o.current(), o.peer.session.principal)),
            |tx, revision| {
                let position = tx.positions.space_position;
                let signed =
                    commonfabric_core_exec::follow_upgrade_statement!(&proof, key.did(), position)
                        .sign(key)
                        .map_err(|_| api::Failure::Refused(ReasonClass::Guard))?;
                let digest = signed
                    .digest()
                    .map_err(|_| api::Failure::Refused(ReasonClass::Guard))?;
                tx.writer.advance_with_admission(
                    key.did(),
                    &signed,
                    proof.observation(),
                    Some(release_admission(digest, revision, f, owner, &changes)),
                )?;
                Ok(digest)
            },
        )?;
        Ok(Some(receipt))
    }
}

fn refused(view: &mut Stage, reason: String) {
    view.state = State::Refused;
    view.refusal = Some(reason);
}

/// Shows why a release was not installed. The release itself is refused only
/// if this build could compare it with the running plan.
fn not_installed(view: &mut Stage, error: &(dyn std::error::Error + Send + Sync + 'static)) {
    refused(view, error.to_string());
    if error.is::<Predecessor>() {
        view.state = State::Unavailable;
    }
}

fn acquire_turn(dir: &Shared, id: SpaceId) -> HostResult<crate::directory::create::Turn> {
    dir.following.runtime().handle.block_on(async {
        tokio::select! {
            _=dir.stop.cancelled()=> Err("Directory stopped".into()),
            turn=dir.turn(id)=> Ok(turn?),
        }
    })
}

/// When to refresh a release again.
pub(super) struct Again {
    pub(super) delay: Duration,
    /// The gate's next change for each space it refused.
    pub(super) gated: Vec<BoxFuture<'static, ()>>,
    /// Keeps each space loaded whose upgrades the next refresh continues.
    /// Only an installed release, or a change to the source or the space,
    /// adds one, so a source that cannot be read does not keep one loaded.
    pub(super) open: Leases,
    /// The spaces whose follow this refresh brought to no state of
    /// FOLLOW-51.
    pub(super) unfinished: BTreeMap<SpaceId, Unfinished>,
}

/// The space's turn, or `None` if the gate refused it, whose next change
/// `gated` then holds.
fn admitted_turn(
    dir: &Shared,
    id: SpaceId,
    gated: &mut Vec<BoxFuture<'static, ()>>,
) -> HostResult<Option<crate::directory::create::Turn>> {
    let changed = dir.gate_changed(id);
    match acquire_turn(dir, id) {
        Ok(turn) => Ok(Some(turn)),
        Err(error) if error.is::<GateRefusal>() => {
            gated.push(changed);
            Ok(None)
        }
        Err(error) => Err(error),
    }
}

/// Looks for a release for each space of `mirror`, and installs it where the
/// follow says so. Each space stays loaded until its look is done, and
/// `opened` holds the leases of those that already do.
pub(super) fn refresh(dir: &Arc<Shared>, mirror: &Mirror, mut opened: Leases) -> HostResult<Again> {
    let key = mirror.key;
    let mut ids = mirror.spaces.lock().unwrap().clone();
    let mut again = Again {
        delay: Duration::MAX,
        gated: vec![],
        open: Leases::new(),
        unfinished: ids.iter().map(|&id| (id, Unfinished::Stopped)).collect(),
    };
    for &id in &ids {
        opened.entry(id).or_insert_with(|| dir.lease(id));
    }
    // A wake ticket completes after its destination has had a turn.
    // Never hold another space's writer while waiting for that turn.
    for id in ids.clone() {
        let restored = restore_follower(dir, key, id, &mut again);
        if !again.settle(dir, restored)?.unwrap_or(false) {
            ids.remove(&id);
        }
    }
    opened.retain(|id, _| ids.contains(id));
    let read = || {
        let source = Source::open(dir, key);
        let history = source.as_ref().and_then(|s| History::read(&s.records, key));
        (source, history)
    };
    let (mut source, mut history) = read();
    if source.as_ref().is_none_or(|s| s.expires != u64::MAX) {
        again.delay = Duration::from_secs(2);
    }
    for (id, lease) in opened {
        // The migration of another space can outlast what a peer sent.
        if source.as_ref().is_some_and(|s| s.expires <= now()) {
            (source, history) = read();
        }
        let source = source.as_ref();
        let looked = look(dir, mirror, id, lease, source, history.as_ref(), &mut again);
        again.settle(dir, looked)?;
    }
    Ok(again)
}

impl Again {
    /// Has the next refresh look again, for which the space stays loaded.
    fn go_on(&mut self, mirror: &Mirror, id: SpaceId, dest: Destination<'_>) {
        self.unfinished.insert(id, Unfinished::Continues);
        self.open.extend(dest.into_lease().map(|lease| (id, lease)));
        mirror.changed.notify_one();
    }

    /// Logs the error of one space, so that the others go on without it.
    fn settle<T>(&mut self, dir: &Shared, result: HostResult<T>) -> HostResult<Option<T>> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(error) if dir.stop.is_cancelled() => Err(error),
            Err(error) => {
                crate::auth::log_error("Release refresh failed", error);
                self.delay = self.delay.min(Duration::from_secs(2));
                Ok(None)
            }
        }
    }
}

/// Installs what a restored backup lacks. False if the gate refused the
/// space.
fn restore_follower(
    dir: &Arc<Shared>,
    key: Key,
    id: SpaceId,
    again: &mut Again,
) -> HostResult<bool> {
    let Some(mut turn) = admitted_turn(dir, id, &mut again.gated)? else {
        return Ok(false);
    };
    if let Some(live) = turn.slot.live.as_mut() {
        let position = live.position;
        replay::restore(dir, live, key)?;
        if live.position != position {
            dir.invalidate_home(id);
        }
    }
    Ok(true)
}

/// Looks for a release for one space, which `lease` keeps loaded meanwhile.
fn look(
    dir: &Arc<Shared>,
    mirror: &Mirror,
    id: SpaceId,
    lease: Lease,
    source: Option<&Source<'_>>,
    history: Option<&History>,
    again: &mut Again,
) -> HostResult<()> {
    let key = mirror.key;
    let Some(turn) = admitted_turn(dir, id, &mut again.gated)? else {
        return Ok(());
    };
    let Some(live) = turn.slot.live.as_ref() else {
        return Ok(());
    };
    let Some(f) = live
        .core
        .store()
        .list_follows()?
        .into_iter()
        .find(|f| f.status == Status::Active && Key::from(f) == key)
    else {
        return Ok(());
    };
    let revision = live
        .core
        .running(LineageId(key.lineage))
        .map_or(0, |v| v.revision);
    let target = history.and_then(|h| h.target(f, None));
    let previous = target
        .map(|r| live.core.release_refusal(f.follow_id, r.digest))
        .transpose()?
        .flatten();
    drop(turn);
    let mut view = history.map(|h| h.observation(f));
    let prepared = if let (Some(h), Some(s), Some(v)) = (history, source, &mut view)
        && let Some(r) = target
    {
        v.number = Some(r.number);
        if let Some(refusal) = previous {
            v.changes = refusal.changes;
            v.difference = refusal.difference;
            refused(v, refusal.reason);
            None
        } else {
            let due = r.time.saturating_add(f.settings.hold_ms);
            if due > now() && f.settings.mode == api::Mode::Auto {
                again.delay = again
                    .delay
                    .min(Duration::from_millis(due.saturating_sub(now())))
            }
            match Material::fetch(&dir.following, s, r, f.settings.keeps_source) {
                Some(material) => Some(Prepared {
                    history: h,
                    source: s,
                    release: r,
                    material,
                    follow: f,
                    revision,
                }),
                None => {
                    v.state = State::Unavailable;
                    again.delay = again.delay.min(Duration::from_secs(2));
                    None
                }
            }
        }
    } else {
        None
    };
    let Some(turn) = admitted_turn(dir, id, &mut again.gated)? else {
        return Ok(());
    };
    let mut dest = Destination::Automatic {
        turn: Some(turn),
        lease,
    };
    let Ok(live) = dest.live() else {
        return Ok(());
    };
    if !live.core.store().list_follows()?.contains(&f) {
        again.go_on(mirror, id, dest);
        return Ok(());
    }
    let mut installed = false;
    if let (Some(p), Some(v)) = (prepared, &mut view) {
        let result = p.install(dir, &mut dest, v, None, None);
        if result.as_ref().is_err_and(|e| e.is::<GateRefusal>()) {
            // The gate closed between migration pages. The next refresh
            // finds it refused and waits for it.
            again.delay = again.delay.min(Duration::from_secs(2));
            return Ok(());
        }
        let Ok(live) = dest.live() else { return Ok(()) };
        if result.is_err() && !live.core.store().list_follows()?.contains(&f) {
            again.go_on(mirror, id, dest);
            return Ok(());
        }
        match result {
            Ok(Some(out)) if matches!(out.disposition, Disposition::Committed { .. }) => {
                installed = true;
                checkpoint(&dir.space_root(id), id, live.core.store())?;
                live.position = live
                    .core
                    .store()
                    .reader()?
                    .read(|s| Ok(s.image_positions()?.space_position + 1))?;
                v.observed_digest = Some(p.release.digest);
                v.number = None;
            }
            Ok(Some(_)) => refused(v, "guard".into()),
            Err(err) if err.is::<migration::Restage>() => {
                let newer = err
                    .downcast_ref::<migration::Restage>()
                    .is_some_and(|restage| restage.newer);
                again.delay = again.delay.min(Duration::from_millis(25));
                again.unfinished.insert(id, Unfinished::Continues);
                dest.reclaim(dir, LineageId(key.lineage))?;
                if newer {
                    again.go_on(mirror, id, dest);
                }
                return Ok(());
            }
            Err(err) => not_installed(v, &*err),
            Ok(None) => {}
        }
        if v.state == State::Refused {
            dest.live()?
                .core
                .refuse_release(f.follow_id, p.release.digest, v)?;
        }
    }
    let Ok(live) = dest.live() else { return Ok(()) };
    if !installed
        && !f.replacement_applied
        && let (Some(s), Some(h)) = (source, history)
        && h.deprecation.is_some()
    {
        match replacement::install(dir, live, f, s, h, None) {
            Ok(Some(out)) if matches!(out.disposition, Disposition::Committed { .. }) => {
                installed = true;
                dir.refresh_following(live)?;
                live.position = live
                    .core
                    .store()
                    .reader()?
                    .read(|s| Ok(s.image_positions()?.space_position + 1))?;
            }
            Err(e) => {
                if let Some(v) = &mut view {
                    not_installed(v, &*e);
                }
            }
            _ => {}
        }
    }
    // A cutover can record its refusal, which takes a batch.
    if !installed {
        dest.advance_image(dir)?;
    }
    let Destination::Automatic {
        turn: Some(turn), ..
    } = &mut dest
    else {
        return Ok(());
    };
    if turn.slot.live.is_none() {
        return Ok(());
    }
    turn.slot.update(|mut live| {
        let prior = live.stages.remove(&f.follow_id);
        let changed = prior != view;
        if let Some(v) = view {
            live.stages.insert(f.follow_id, v);
        }
        if changed || installed {
            live.publication_changed(installed)?;
        }
        compare::start(dir, &mut live);
        Ok(live)
    })?;
    if installed {
        dir.invalidate_home(id);
        // The next refresh looks for a release that follows this one, also
        // if the copy that this one replaced cannot be deleted now.
        again.unfinished.insert(id, Unfinished::Continues);
        mirror.changed.notify_one();
    }
    dest.reclaim(dir, LineageId(key.lineage))?;
    if installed {
        again.go_on(mirror, id, dest);
    } else {
        again.unfinished.remove(&id);
    }
    Ok(())
}

#[cfg(test)]
#[tokio::test]
async fn a_refresh_skips_a_follower_the_gate_refuses_until_the_gate_changes() {
    use crate::interconnect::GateTable;
    use futures_util::poll;

    let root = tempfile::tempdir().unwrap();
    let gate = Arc::new(GateTable::default());
    let directory =
        crate::directory::Directory::gated(root.path(), Default::default(), Some(gate.clone()))
            .unwrap();
    let shared = directory.shared.clone();
    shared
        .following
        .start(
            &shared,
            Arc::new(SigningKey::from_seed(&[13; 32])),
            Weak::new(),
        )
        .unwrap();
    let [sealed, open] = [[1; 32], [2; 32]];
    for id in [sealed, open] {
        gate.open(&crate::auth::did(&id), 1);
    }
    let name = crate::auth::did(&sealed);
    gate.seal(&name);
    let mirror = Arc::new(Mirror {
        key: Key {
            source: [3; 32],
            lineage: [4; 32],
            issuer: [5; 32],
        },
        spaces: Mutex::new([sealed, open].into()),
        changed: Notify::new(),
        requested: Default::default(),
        completed: Default::default(),
        opened: mpsc::unbounded_channel().0,
    });
    let refresh = || {
        let (shared, mirror) = (shared.clone(), mirror.clone());
        async move {
            tokio::task::spawn_blocking(move || refresh(&shared, &mirror, Leases::new()).unwrap())
                .await
                .unwrap()
        }
    };
    let mut again = refresh().await;
    assert_eq!(again.gated.len(), 1);
    assert!(poll!(&mut again.gated[0]).is_pending());
    gate.open(&name, 2);
    assert!(poll!(&mut again.gated[0]).is_ready());
    assert!(refresh().await.gated.is_empty());
    directory.shutdown().await;
}

#[cfg(test)]
#[test]
fn a_release_reports_why_a_new_plan_cannot_be_installed() {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_ir::plan::{TemplateNode, decode_hashed_executable, executable_hash};

    let source = r#"
        import {fetch, pattern, UI, type PatternState} from "@commonfabric/pattern-language";
        export const Page = pattern((_: PatternState<{}>) => {
            const page = fetch({url: "/"});
            return { [UI]: <div title="text">{page.result?.text ?? ""}</div> };
        });"#;
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        lock: None,
        edits: Default::default(),
        lock_mode: LockMode::Init,
        limits: Default::default(),
    })
    else {
        panic!("The pattern does not compile")
    };
    let (listed, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
    let mut unlisted = listed.clone();
    let mut renamed = 0;
    for template in unlisted.templates.values_mut() {
        if let TemplateNode::Element { attributes, .. } = &mut template.root
            && let Some(value) = attributes.remove(&"title".into())
        {
            attributes.insert("popover".into(), value);
            renamed += 1;
        }
    }
    assert_eq!(renamed, 1);
    let mut active = listed.clone();
    let (&id, effect) = active.effects.iter().next().unwrap();
    let receiver = active.handlers.get_mut(&effect.receiver).unwrap();
    receiver.effects.effects.insert(id);
    let offer = |plan: &ExecutablePlan, running| {
        let hash = executable_hash(plan).unwrap();
        let plan = InstalledPlan::from_executable(plan.clone(), hash).unwrap();
        Material {
            admission: plan.verified().admit_new(),
            plan: Arc::new(plan),
            lock: vec![],
            imports: vec![],
            bundle: None,
        }
        .plan_after(running)
        .map(|_| ())
        .map_err(|reason| reason.to_string())
    };
    let before = executable_hash(&listed).unwrap();
    assert_eq!(offer(&listed, None), Ok(()));
    for (plan, reason) in [
        (
            &unlisted,
            "The release uses an element or attribute that a new plan may not use",
        ),
        (
            &active,
            "The release has a response handler with state or effects",
        ),
    ] {
        assert_eq!(offer(plan, None).unwrap_err(), reason);
        assert_eq!(offer(plan, Some(before)).unwrap_err(), reason);
        // A release can name the plan that the space already runs.
        let held = executable_hash(plan).unwrap();
        assert_eq!(offer(plan, Some(held)), Ok(()));
    }
}

pub(super) fn apply(
    dir: &Shared,
    live: &mut Live,
    owner: OwnerApply<'_>,
    lineage: LineageId,
    target: Apply,
    branch: Option<(u64, &[u8])>,
) -> HostResult<Outcome> {
    if branch.is_none()
        && let Apply::Replacement(digest) = target
        && let Some(f) = live
            .core
            .store()
            .list_follows()?
            .into_iter()
            .find(|f| f.status == Status::Active && f.target.lineage == lineage.0)
        && let Some(s) = Source::open_for(dir, Key::from(&f), Some(live.core.space_id()))
        && let Some(h) = History::read(&s.records, Key::from(&f))
        && let Ok(Some(out)) = replacement::install(dir, live, f, &s, &h, Some((owner, digest)))
    {
        return Ok(out);
    }
    apply_release(
        dir,
        &mut Destination::Held(live),
        owner,
        lineage,
        target,
        branch,
        None,
    )
}

pub(super) fn apply_release(
    dir: &Shared,
    dest: &mut Destination<'_>,
    owner: OwnerApply<'_>,
    lineage: LineageId,
    target: Apply,
    branch: Option<(u64, &[u8])>,
    expected: Option<Hash>,
) -> HostResult<Outcome> {
    let core = dest.core()?;
    if let Apply::Release(n) = target
        && let Some(f) = core
            .store()
            .list_follows()?
            .into_iter()
            .find(|f| f.status == Status::Active && f.target.lineage == lineage.0)
    {
        let key = Key::from(&f);
        if let Some(source) = Source::open_for(dir, key, Some(core.space_id()))
            && let Some(history) = History::read(&source.records, key)
            && let Some(release) = history.target(f, Some(n))
            && expected.is_none_or(|digest| digest == release.digest)
            && let Some(material) =
                Material::fetch(&dir.following, &source, release, f.settings.keeps_source)
        {
            let revision = core.running(lineage).map_or(0, |s| s.revision);
            let p = Prepared {
                history: &history,
                source: &source,
                release,
                material,
                follow: f,
                revision,
            };
            if let Ok(Some(out)) =
                p.install(dir, dest, &mut history.observation(f), Some(owner), branch)
            {
                if branch.is_none() && matches!(out.disposition, Disposition::Committed { .. }) {
                    // Publish the verified digest with the cutover. The next
                    // mirror turn may already have another release to stage.
                    let mut view = history.observation(f);
                    view.observed_digest = Some(release.digest);
                    let stages = match dest {
                        Destination::Replay(_, stages) => &mut **stages,
                        _ => &mut dest.live()?.stages,
                    };
                    stages.insert(f.follow_id, view);
                }
                return Ok(out);
            }
        }
    }
    let event = owner.current();
    if branch.is_some() {
        return Ok(Outcome {
            not_kept: vec![],
            observation: None,
            event: Some(event.key.to_vec()),
            request: None,
            generation: dest.live()?.generation,
            disposition: Disposition::Refused {
                reason: commonfabric_core_store::schema::outcome::Reason::new(ReasonClass::Guard),
            },
        });
    }
    Ok(dest.core()?.apply(event, lineage, target, |_, _| {
        Err(api::Failure::Refused(ReasonClass::Guard))
    })?)
}

pub(super) fn replacement_plan(
    dir: &Shared,
    live: &Live,
    actor: PrincipalId,
    bytes: &[u8],
) -> Option<(Target, u64, ExecutablePlan)> {
    let Statement::Publication(p) = SignedStatement::decode_stored(bytes).ok()?.statement else {
        return None;
    };
    let Action::Deprecate {
        replacement: Some(r),
        ..
    } = p.action
    else {
        return None;
    };
    let map = r.map?;
    let key = Key {
        source: r.source_space.digest(),
        lineage: r.lineage,
        issuer: actor.0,
    };
    let target = Target {
        source_space: key.source,
        lineage: r.lineage,
        publisher: PrincipalId(map.publisher.digest()),
    };
    let (records, remote) = if key.source == live.core.space_id() {
        (live.core.releases(actor, LineageId(r.lineage)).ok()?, None)
    } else {
        let s = Source::open_for(dir, key, Some(live.core.space_id()))?;
        (s.records.clone(), Some(s))
    };
    let h = History::read(&records, key)?;
    let release = h.releases.iter().find(|v| {
        v.number == map.number
            && v.publisher == target.publisher.0
            && v.publisher == h.publisher
            && !h.retracted.contains(&v.number)
    })?;
    let bytes = if let Some(s) = remote {
        s.read(release.plan)?
    } else {
        live.core.executable_bytes(PlanHash(release.plan)).ok()??
    };
    let plan = InstalledPlan::install(&bytes, PlanHash(release.plan)).ok()?;
    Some((target, map.number, plan.verified().executable().clone()))
}

/// Only a readable and verified home publication can supply a publisher.
pub(super) fn publisher(
    dir: &Shared,
    source: Hash,
    lineage: Hash,
    issuer: PrincipalId,
    held: Option<SpaceId>,
) -> Option<PrincipalId> {
    let key = Key {
        source,
        lineage,
        issuer: issuer.0,
    };
    let view = Source::open_for(dir, key, held)?;
    Some(PrincipalId(History::read(&view.records, key)?.publisher))
}
