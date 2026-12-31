//! Moves the instances that a pattern created to the version that a save
//! gives to their own pattern (LIFE-15).

use std::collections::BTreeSet;

use commonfabric_core_ir::plan::{InputId, RelationId};
use commonfabric_core_store::binding::CreatedUpgrade;
use commonfabric_core_verify::{
    VerifiedPlan,
    upgrade::{Target, UpgradePlan},
};

use super::*;
use crate::upgrade::{Moves, Versions, broken_binding, passed_list};

/// What a save needs to compare the patterns that its entry creates.
#[derive(Clone, Copy, Default)]
pub struct CreatedSources<'a> {
    /// The locks of [`SpaceInstance::created_locks`], by the hash of their
    /// bundle. An instance whose lock is missing stays on its version.
    pub locks: &'a [(Hash, LockSnapshot<'a>)],
    /// The plans of the created patterns that come with
    /// [`CompiledSave::recompiled`], by the path of their declaration.
    pub recompiled: &'a [(String, VerifiedPlan<'a>)],
}

/// Why the instances of a created pattern cannot take its new version.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CreatedRefusal {
    Upgrade(UpgradeRejection),
    /// A migration covers the installed pattern only. The target is absent if
    /// the comparison does not show which column needs one.
    MigrationRequired(Option<Target>),
    /// They stay on an earlier version, and that one cannot use the list that
    /// another pattern gives them once the save has changed it.
    KeptList(RelationId),
    /// The new version keeps this list in place of one that the source has lost.
    /// Their rows are in the old one. The patterns that share a list keep it
    /// under the name of one of them, and that one can leave the source.
    RetiredList(RelationId),
    /// They pass a list to instances that stay on an earlier version, or get
    /// one from them.
    Connected,
}

/// A created pattern with instances that an accepted save left on an earlier
/// version. They missed one, because an earlier server or a followed release
/// moved only the installed pattern.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct HeldBack {
    /// The version that they stay on.
    pub plan: PlanHash,
    pub reason: CreatedRefusal,
    /// The space has rows that the tables of the new version cannot hold, so it
    /// refuses to create another instance.
    pub stops_creation: bool,
}

/// What a save does to the patterns that its entry creates.
#[derive(Default)]
pub(super) struct Created {
    pub upgrades: Vec<CreatedUpgrade>,
    pub changes: Vec<SchemaChange>,
    /// The label changes among `changes` that the compiler made.
    pub by_runtime: Vec<SchemaChange>,
    pub open_to_reader: Vec<Target>,
}

/// Instances that leave the plan `from` for the version at `next`.
struct Step<'a> {
    from: PlanHash,
    next: usize,
    versions: Versions<'a>,
    report: UpgradePlan,
    /// The installed version names this plan. Instances on an older one missed
    /// a version, and they stay where they are if they cannot move now.
    current: bool,
}

/// A plan that instances run, with the plans that it names.
struct Stored {
    hash: PlanHash,
    plan: ExecutablePlan,
    imports: Vec<(PlanHash, ExecutablePlan)>,
}

impl Stored {
    /// The plan to compare. A plan that an earlier compiler wrote can break a
    /// rule that this server checks.
    fn schema(&self) -> Option<PlanSchema<'_>> {
        PlanSchema::stored_bundle(&self.plan, self.hash, &self.imports).ok()
    }
}

/// The pattern that an entry of the lock belongs to, such as `entry#Note` in
/// `input:entry#Note.title`.
fn pattern(name: &str) -> Option<&str> {
    let path = name.split_once(':').map_or(name, |(_, path)| path);
    let start = path.find('#')? + 1;
    let end = path[start..].find(['/', '.'])?;
    Some(&path[..start + end])
}

/// The path of a pattern of the source, as the lock names it.
fn declared_path(item: &SourcePlan<'_>, compiled: &CompiledSave<'_>) -> String {
    let entry = item.entry == compiled.files.entry;
    let module = if entry { "entry" } else { item.entry };
    format!("{module}#{}", item.export)
}

/// Finds the pattern that continues a stored one under its own name or a new
/// one. Any number that it still has shows this. If the author gave some of its
/// numbers to another pattern, the one with the same name continues it. A
/// pattern that the source had lost gets new numbers when it returns, so it
/// continues nothing.
fn successor<'a>(
    plan: &ExecutablePlan,
    path: &str,
    before: &LockSnapshot<'_>,
    after: &LockSnapshot<'a>,
) -> Option<&'a str> {
    let interface = &plan.interface;
    let inputs = plan.inputs.keys().map(|id| id.0);
    let outputs = interface.outputs.keys().map(|id| id.0);
    let verbs = interface.verbs.keys().map(|id| id.0);
    let views = plan.views.keys().map(|id| id.0);
    let relations = plan.relations.keys().map(|id| id.0);
    let mut found = inputs
        .chain(outputs)
        .chain(verbs)
        .chain(views)
        .chain(relations)
        .filter(|&id| before.declaration(id).and_then(pattern) == Some(path))
        .filter_map(|id| after.declaration(id).and_then(pattern))
        .peekable();
    let first = found.peek().copied();
    found.find(|&name| name == path).or(first)
}

/// A list that the instance keeps itself has a default and an array of
/// row references. A list passed by another instance has a handle.
fn stored_list(plan: &ExecutablePlan, input: InputId) -> Option<RelationId> {
    let Some(row) = plan.list_input(input) else {
        return passed_list(plan, plan.inputs.get(&input)?.ty);
    };
    plan.relations
        .iter()
        .find_map(|(&id, relation)| (relation.row_type == row).then_some(id))
}

/// Each list that the new version keeps in another table, with its new number.
fn replaced_lists<'a>(
    old: &'a ExecutablePlan,
    new: &'a ExecutablePlan,
) -> impl Iterator<Item = (RelationId, RelationId)> + 'a {
    old.inputs.keys().filter_map(move |&id| {
        let before = stored_list(old, id)?;
        let next = stored_list(new, id)?;
        (before != next).then_some((before, next))
    })
}

/// Compares created instances under the writer of a space. The standalone
/// worker owns the store directly.
pub struct CreatedPlans<'a> {
    pub store: &'a Store,
}

impl SpaceInstance {
    pub(super) fn created_plans(&self) -> CreatedPlans<'_> {
        CreatedPlans { store: &self.store }
    }

    pub fn created_locks(&self, lineage: LineageId) -> binding::Result<BTreeMap<Hash, Vec<u8>>> {
        self.created_plans().created_locks(lineage)
    }

    pub fn created_held_back(&self, compiled: &CompiledSave<'_>) -> binding::Result<Vec<HeldBack>> {
        let (_, imports) = compiled.plans.split_last().ok_or(INVALID)?;
        self.created_plans().created_held_back(compiled, |next| {
            verify_plan(imports[next].plan).map_err(|_| INVALID)
        })
    }
}

impl CreatedPlans<'_> {
    /// A standalone worker keeps the imports of its installed version in the
    /// subplan declarations. It has already verified the offered plans.
    pub fn worker_upgrades(
        &self,
        compiled: &CompiledSave<'_>,
        previous: PlanHash,
        plans: &[VerifiedPlan<'_>],
        changes: &mut WriterChanges,
    ) -> binding::Result<std::result::Result<Vec<CreatedUpgrade>, SaveRefusal>> {
        let (root, imports) = plans.split_last().ok_or(INVALID)?;
        if plans.len() != compiled.plans.len()
            || plans
                .iter()
                .zip(compiled.plans)
                .any(|(verified, item)| !std::ptr::eq(verified.executable(), item.plan))
        {
            return Err(INVALID);
        }
        let prior = self.plan(previous)?;
        let linked = self.referenced_imports(&prior, &[])?;
        let old = PlanSchema::stored_bundle(&prior, previous, &linked).map_err(|_| INVALID)?;
        let versions = Versions {
            old: &old,
            new: root,
        };
        let current = || Ok(linked.iter().map(|(hash, _)| *hash).collect());
        let created = match self.created_upgrades(
            compiled,
            &|_| false,
            current,
            versions,
            LabelBasis::Installed,
            imports,
        )? {
            Ok(created) => created,
            Err(reason) => return Ok(Err(reason)),
        };
        let WriterChanges::V1(all) = changes;
        let WriterChanges::V1(more) = crate::upgrade::record_writer_changes(&created.changes);
        // A list shared by the entry and a created pattern has one writer change.
        for change in more {
            if !all.contains(&change) {
                all.push(change);
            }
        }
        Ok(Ok(created.upgrades))
    }

    /// The locks of the sources whose created instances the space runs, by the
    /// hash of their bundle. A save compares each instance under its own lock.
    pub fn created_locks(&self, lineage: LineageId) -> binding::Result<BTreeMap<Hash, Vec<u8>>> {
        let mut locks = BTreeMap::new();
        let mut plans = self.store.read(|s| s.created_plans(lineage))?;
        // A part can still run a declaration from an earlier source bundle.
        // Keep its lock even when there is no created instance of that plan.
        let parts = self.store.read(|s| s.stored_parts(lineage))?;
        if !parts.is_empty()
            && let Some(root) = self.store.active_plan(lineage)?
        {
            for (hash, part) in self.referenced_imports(&self.plan(root)?, &[])? {
                if parts.contains(&part.header.lineage) {
                    plans.insert(hash);
                }
            }
        }
        for plan in plans {
            if let Some(bundle) = self.store.source_bundle_hash(plan)?
                && !locks.contains_key(&bundle)
                && let Some(lock) = self.store.source_lock(plan)?
            {
                locks.insert(bundle, lock);
            }
        }
        Ok(locks)
    }

    /// Compares each created pattern with the plans that its instances run.
    /// `labels` is the basis for the installed pattern.
    pub(super) fn created_upgrades(
        &self,
        compiled: &CompiledSave<'_>,
        removed: &dyn Fn(Id) -> bool,
        current: impl FnOnce() -> binding::Result<BTreeSet<PlanHash>>,
        installed: Versions<'_>,
        labels: LabelBasis<'_>,
        candidates: &[VerifiedPlan<'_>],
    ) -> binding::Result<std::result::Result<Created, SaveRefusal>> {
        let (root, imports) = compiled.plans.split_last().ok_or(INVALID)?;
        let hashes = import_hashes(imports)?;
        let running = self
            .store
            .read(|s| s.created_plans(root.plan.header.lineage))?;
        // An application with state needs the same declaration comparison
        // as a created instance. There is no instance to move for a part.
        let mut compare = running.clone();
        let parts = if installed.old.sub_plans.is_empty() {
            BTreeSet::new()
        } else {
            self.store
                .read(|s| s.stored_parts(root.plan.header.lineage))?
        };
        let current = if parts.is_empty() && compare.iter().all(|hash| hashes.contains(hash)) {
            BTreeSet::new()
        } else {
            current()?
        };
        if !parts.is_empty() {
            for &hash in current.iter().filter(|h| !hashes.contains(h)) {
                if parts.contains(&self.plan(hash)?.header.lineage) {
                    compare.insert(hash);
                }
            }
        }
        let stored = self.stored(compare.iter().filter(|hash| !hashes.contains(hash)))?;
        let schemas: Vec<_> = stored.iter().map(Stored::schema).collect();
        let named = stored
            .iter()
            .zip(&schemas)
            .filter(|(old, _)| current.contains(&old.hash))
            .filter_map(|(old, schema)| Some((old.hash, schema.as_ref()?)))
            .collect::<Vec<_>>();
        let recompiled = self.recompiled(compiled, installed, labels, removed, &named)?;

        let mut steps = Vec::new();
        for (old, schema) in stored.iter().zip(&schemas) {
            let from = old.hash;
            let current = current.contains(&from);
            let Some(schema) = schema else {
                if current {
                    return Err(INVALID);
                }
                continue;
            };
            let Some((next, lock)) = self.next_version(old, compiled)? else {
                continue;
            };
            let versions = Versions {
                old: schema,
                new: &candidates[next],
            };
            let labels = match recompiled.get(&from) {
                Some(plan) => LabelBasis::Recompiled(plan),
                None => LabelBasis::Installed,
            };
            match self.compare_created(versions, labels, lock, compiled.lock)? {
                Ok(report) => steps.push(Step {
                    from,
                    next,
                    versions,
                    report,
                    current,
                }),
                // The author has said that nothing continues the old list, so
                // its rows stay with the version that shows them.
                Err(CreatedRefusal::RetiredList(_)) => {}
                Err(reason) if current => {
                    return Ok(Err(SaveRefusal::Created { plan: from, reason }));
                }
                Err(_) => {}
            }
        }

        // Each pass keeps back instances that missed a version, or it ends.
        loop {
            let created = steps.iter().map(|step| (step.from, step.versions));
            let moves = Moves {
                installed,
                created: created.collect(),
            };
            let Some(broken) = broken_binding(self.store, removed, &moves)? else {
                break;
            };
            let missed = steps
                .iter()
                .position(|step| !step.current && broken.created.contains(&step.from));
            if let Some(index) = missed {
                steps.remove(index);
                continue;
            }
            let kept = broken.stays.and_then(|(plan, input)| {
                let old = stored.iter().find(|old| old.hash == plan)?;
                let relation = passed_list(&old.plan, old.plan.inputs.get(&input)?.ty)?;
                Some((plan, CreatedRefusal::KeptList(relation)))
            });
            let moved = broken.created.first();
            let moved = moved.map(|&plan| (plan, CreatedRefusal::Upgrade(broken.reason)));
            return Ok(Err(match kept.or(moved) {
                Some((plan, reason)) => SaveRefusal::Created { plan, reason },
                None => SaveRefusal::Upgrade(broken.reason),
            }));
        }

        let mut created = Created::default();
        let mut upgrades = BTreeMap::<usize, Vec<PlanHash>>::new();
        for step in steps {
            if running.contains(&step.from) {
                upgrades.entry(step.next).or_default().push(step.from);
            }
            created.open_to_reader.extend(step.report.open_to_reader);
            for (all, more) in [
                (&mut created.changes, step.report.changes),
                (&mut created.by_runtime, step.report.by_runtime),
            ] {
                for change in more {
                    if !all.contains(&change) {
                        all.push(change);
                    }
                }
            }
        }
        // The tables follow the source also where no instance moves. One that
        // stays on an earlier version works with the new tables (LIFE-15).
        for (index, item) in imports.iter().enumerate() {
            if !upgrades.contains_key(&index)
                && !self.store.changed_release_layouts(item.plan)?.is_empty()
                && self.store.layout_fits(item.plan)?
            {
                upgrades.insert(index, Vec::new());
            }
        }
        created.upgrades = upgrades
            .into_iter()
            .map(|(plan, from)| CreatedUpgrade { plan, from })
            .collect();
        Ok(Ok(created))
    }

    /// The plans that this compiler makes of the installed version's patterns,
    /// by the plan that the instances run. As for the installed pattern, they
    /// decide about a label only if the space could take them (LIFE-96).
    fn recompiled<'a>(
        &self,
        compiled: &CompiledSave<'a>,
        installed: Versions<'_>,
        labels: LabelBasis<'_>,
        removed: &dyn Fn(Id) -> bool,
        named: &[(PlanHash, &PlanSchema<'_>)],
    ) -> binding::Result<BTreeMap<PlanHash, &'a VerifiedPlan<'a>>> {
        let LabelBasis::Recompiled(root) = labels else {
            return Ok(BTreeMap::new());
        };
        let mut plans = BTreeMap::new();
        for &(hash, _) in named {
            let path = self.store.declaration_path(hash)?;
            let mut recompiled = compiled.created.recompiled.iter();
            if let Some((_, plan)) = recompiled.find(|(name, _)| path.as_ref() == Some(name)) {
                plans.insert(hash, plan);
            }
        }
        let created = named.iter().filter_map(|&(hash, old)| {
            let new = *plans.get(&hash)?;
            Some((hash, Versions { old, new }))
        });
        let moves = Moves {
            installed: Versions {
                old: installed.old,
                new: root,
            },
            created: created.collect(),
        };
        if broken_binding(self.store, removed, &moves)?.is_some() {
            plans.clear();
        }
        Ok(plans)
    }

    /// The created patterns whose instances an accepted save left on an earlier
    /// version. A pattern that the source no longer has is not among them.
    pub fn created_held_back<'a>(
        &self,
        compiled: &CompiledSave<'_>,
        mut candidate: impl FnMut(usize) -> binding::Result<VerifiedPlan<'a>>,
    ) -> binding::Result<Vec<HeldBack>> {
        let (root, imports) = compiled.plans.split_last().ok_or(INVALID)?;
        let hashes = import_hashes(imports)?;
        let running = self
            .store
            .read(|s| s.created_plans(root.plan.header.lineage))?;
        let mut held = Vec::new();
        for old in self.stored(running.iter().filter(|hash| !hashes.contains(hash)))? {
            let Some((next, lock)) = self.next_version(&old, compiled)? else {
                continue;
            };
            let plan = imports[next].plan;
            let new = candidate(next)?;
            let reason = match old.schema() {
                None => CreatedRefusal::Upgrade(UpgradeRejection::InvalidLock),
                Some(old) => {
                    let versions = Versions {
                        old: &old,
                        new: &new,
                    };
                    let labels = LabelBasis::Installed;
                    self.compare_created(versions, labels, lock, compiled.lock)?
                        .err()
                        .unwrap_or(CreatedRefusal::Connected)
                }
            };
            held.push(HeldBack {
                plan: old.hash,
                reason,
                stops_creation: !self.store.unfit_tables(plan)?.is_empty(),
            });
        }
        Ok(held)
    }

    fn stored<'a>(
        &self,
        hashes: impl Iterator<Item = &'a PlanHash>,
    ) -> binding::Result<Vec<Stored>> {
        hashes
            .map(|&hash| {
                let plan = self.plan(hash)?;
                Ok(Stored {
                    imports: self.referenced_imports(&plan, &[])?,
                    hash,
                    plan,
                })
            })
            .collect()
    }

    /// The name of the pattern of a stored plan, and the lock under which that
    /// plan was compiled.
    fn declaration<'a>(
        &self,
        old: &Stored,
        compiled: &'a CompiledSave<'a>,
    ) -> binding::Result<Option<(String, &'a LockSnapshot<'a>)>> {
        let bundle = self.store.source_bundle_hash(old.hash)?;
        let created = compiled.created.locks.iter();
        let lock = compiled
            .previous_lock
            .into_iter()
            .chain(created.map(|(b, lock)| (Some(*b), lock)))
            .find(|(b, _)| bundle.is_some() && *b == bundle);
        let path = self.store.declaration_path(old.hash)?;
        Ok(path.zip(lock.map(|(_, lock)| lock)))
    }

    /// The position of the version that succeeds a stored plan, and the lock
    /// under which that plan was compiled.
    fn next_version<'a>(
        &self,
        old: &Stored,
        compiled: &'a CompiledSave<'a>,
    ) -> binding::Result<Option<(usize, &'a LockSnapshot<'a>)>> {
        let Some((path, lock)) = self.declaration(old, compiled)? else {
            return Ok(None);
        };
        let Some(path) = successor(&old.plan, &path, lock, compiled.lock) else {
            return Ok(None);
        };
        let next = compiled.plans[..compiled.plans.len() - 1]
            .iter()
            .position(|item| declared_path(item, compiled) == path);
        Ok(next.map(|index| (index, lock)))
    }

    fn compare_created(
        &self,
        versions: Versions<'_>,
        labels: LabelBasis<'_>,
        before: &LockSnapshot<'_>,
        after: &LockSnapshot<'_>,
    ) -> binding::Result<std::result::Result<UpgradePlan, CreatedRefusal>> {
        let locks = LockUpgradeInput {
            current: before,
            candidate: after,
        };
        let mut input = UpgradeCheckInput::new(versions.old, versions.new, locks);
        input.created = true;
        input.labels = labels;
        let report = match verify_upgrade(&input) {
            Ok(report) => report,
            Err(reason) => return Ok(Err(CreatedRefusal::Upgrade(reason))),
        };
        let mut changes = report.changes.iter();
        if let Some(change) = changes.find(|c| c.row_work() != RowWork::NoRowRewrite) {
            let target = Some(change.target);
            return Ok(Err(CreatedRefusal::MigrationRequired(target)));
        }
        for (before, next) in replaced_lists(versions.old, versions.new) {
            let key = RelationKey {
                lineage: versions.old.header.lineage,
                relation: before,
            };
            let filled = |s: &binding::Snapshot<'_>| {
                Ok(s.relations().contains(&key) && !s.relation_is_empty(key)?)
            };
            if self.store.read(filled)? {
                return Ok(Err(match after.declaration(before.0) {
                    None => CreatedRefusal::RetiredList(next),
                    Some(_) => CreatedRefusal::MigrationRequired(Some(Target::Relation(next))),
                }));
            }
        }
        // The tables can have the fields of a version between these two.
        let plan = versions.new.executable();
        if !self.store.layout_fits(plan)? {
            let field = self.store.read(|s| binding::changed_type(s, None, plan))?;
            let target = field.map(|(relation, field)| Target::Field(relation, field));
            return Ok(Err(CreatedRefusal::MigrationRequired(target)));
        }
        Ok(Ok(report))
    }
}

fn import_hashes(imports: &[SourcePlan<'_>]) -> binding::Result<Vec<PlanHash>> {
    let hashes = imports.iter().map(|item| executable_hash(item.plan));
    Ok(hashes.collect::<std::result::Result<_, _>>()?)
}
