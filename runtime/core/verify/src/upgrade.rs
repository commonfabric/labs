//! Static admission for a LIFE-10 upgrade. The caller supplies the space's
//! current plan, its stored lock and the contracts recorded at binding.
//! The executor owns authorization, live labels, batches and cutover.

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel as kernel;

use crate::{PlanSchema, VerifiedPlan, plan::StoredTypes, verify_plan};

#[cfg(not(target_arch = "wasm32"))]
pub mod compare;
mod writers;
use UpgradeRejection::*;
pub use writers::{WriterBinding, writer_changes};

/// The version 1 lock reserves numbers across all declaration scopes.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum LockScope {
    Relation,
    Fields(RelationId),
    Site,
    Handler,
    View,
    Template,
    Export,
    Policy,
}

/// A reservation survives retirement with its scope and number intact.
#[derive(Debug)]
pub struct LockSnapshot<'a> {
    lineage: LineageId,
    entries: BTreeMap<u32, (LockScope, Option<&'a str>)>,
    active: BTreeMap<(LockScope, &'a str), u32>,
    sites: BTreeMap<u32, SiteId>,
}

impl<'a> LockSnapshot<'a> {
    /// Takes all reservations, including retired ones (no name), and the
    /// compiler's wire identities for the active site numbers.
    pub fn new(
        lineage: LineageId,
        entries: impl IntoIterator<Item = (u32, LockScope, Option<&'a str>)>,
        sites: BTreeMap<u32, SiteId>,
    ) -> Result<Self, UpgradeRejection> {
        let mut lock = Self {
            lineage,
            entries: BTreeMap::new(),
            active: BTreeMap::new(),
            sites,
        };
        for (id, scope, name) in entries {
            if lock.entries.insert(id, (scope, name)).is_some() {
                return Err(InvalidLock);
            }
            if let Some(name) = name
                && (name.is_empty() || lock.active.insert((scope, name), id).is_some())
            {
                return Err(InvalidLock);
            }
        }
        for (&id, &(scope, name)) in &lock.entries {
            if let LockScope::Fields(relation) = scope {
                let Some((LockScope::Relation, parent)) = lock.entries.get(&relation.0) else {
                    return Err(InvalidLock);
                };
                if parent.is_none() && name.is_some() {
                    return Err(InvalidLock);
                }
            }
            if (scope == LockScope::Site && name.is_some()) != lock.sites.contains_key(&id) {
                return Err(InvalidLock);
            }
        }
        if lock.sites.keys().any(|id| !lock.entries.contains_key(id))
            || lock.sites.values().collect::<BTreeSet<_>>().len() != lock.sites.len()
        {
            return Err(InvalidLock);
        }
        Ok(lock)
    }

    /// Allows a fresh name for a retained number, or permanent retirement.
    /// Even a simultaneous swap of two active names is a reassignment.
    pub fn check_extends(&self, base: &Self) -> Result<(), UpgradeRejection> {
        if self.lineage != base.lineage {
            return Err(InvalidLock);
        }
        let previous_sites: BTreeMap<_, _> =
            base.sites.iter().map(|(&id, &site)| (site, id)).collect();
        if self
            .sites
            .iter()
            .any(|(id, site)| previous_sites.get(site).is_some_and(|old| old != id))
        {
            return Err(InvalidLock);
        }
        for (&id, &(scope, name)) in &base.entries {
            let Some(&(next_scope, next_name)) = self.entries.get(&id) else {
                return Err(InvalidLock);
            };
            if scope != next_scope
                || (name.is_none() && next_name.is_some())
                || name
                    .and_then(|n| self.active.get(&(scope, n)))
                    .is_some_and(|&next| next != id)
                || (scope == LockScope::Site
                    && next_name.is_some()
                    && self.sites[&id] != base.sites[&id])
            {
                return Err(InvalidLock);
            }
        }
        Ok(())
    }

    /// The active name of a table, a view or an export. Each begins with the
    /// path of the pattern that declares it. The name of a handler does not,
    /// because several patterns can bind one.
    pub fn declaration(&self, id: u32) -> Option<&'a str> {
        match self.entries.get(&id) {
            Some(&(LockScope::Relation | LockScope::View | LockScope::Export, name)) => name,
            _ => None,
        }
    }

    fn name(&self, scope: LockScope, id: u32) -> Result<&str, UpgradeRejection> {
        match self.entries.get(&id) {
            Some((found, Some(name))) if *found == scope => Ok(name),
            _ => Err(InvalidLock),
        }
    }

    fn retired(&self, id: u32) -> Result<(), UpgradeRejection> {
        match self.entries.get(&id) {
            Some((_, None)) => Ok(()),
            _ => Err(InvalidLock),
        }
    }

    // A bundle can also contain declarations owned by separately compiled
    // sub-plans. Require coverage of this executable, allowing those extras.
    fn covers(&self, plan: &PlanSchema<'_>) -> Result<(), UpgradeRejection> {
        if self.lineage != plan.header.lineage {
            return Err(InvalidLock);
        }
        for (&id, relation) in &plan.relations {
            self.name(LockScope::Relation, id.0)?;
            if fixed_response(plan, id) {
                continue;
            }
            for field in relation.fields.keys() {
                self.name(LockScope::Fields(id), field.0)?;
            }
        }
        for id in plan.handlers.keys() {
            self.name(LockScope::Handler, id.0)?;
        }
        for id in plan.interface.verbs.keys() {
            self.name(LockScope::Export, id.0)?;
        }
        for (id, export) in &plan.interface.queries {
            // A template exposes its view number on the wire. The query
            // behind that view carries the separate export reservation.
            if let Some(view) = plan.views.get(&ViewId(id.0))
                && let Some(template) = view.template
                && view.query == export.query
            {
                self.name(LockScope::View, id.0)?;
                self.name(LockScope::Template, template.0)?;
                self.name(LockScope::Export, export.query.0)?;
            } else {
                self.name(LockScope::Export, id.0)?;
            }
        }
        if let Some(id) = plan.interface.delegate_mount {
            let view = plan.views.get(&id).ok_or(InvalidLock)?;
            let path = self.name(LockScope::View, id.0)?;
            let root = path.strip_suffix("/delegate").ok_or(InvalidLock)?;
            if self.name(LockScope::Template, view.template.ok_or(InvalidLock)?.0)? != path
                || self.name(LockScope::Export, view.query.0)? != format!("delegate:{root}")
            {
                return Err(InvalidLock);
            }
        }
        for (&id, target) in &plan.interface.presentations {
            let view = plan.views.get(&id).ok_or(InvalidLock)?;
            let path = self.name(LockScope::View, id.0)?;
            let template = self.name(LockScope::Template, view.template.ok_or(InvalidLock)?.0)?;
            let export = self.name(LockScope::Export, view.query.0)?;
            if !path.ends_with(&format!(".{}", target.name()))
                || template != path
                || export != format!("output:{path}")
            {
                return Err(InvalidLock);
            }
        }
        for id in plan.interface.outputs.keys() {
            // The `[UI]` that a page gets through an interface has the number
            // of that interface.
            let provided = plan.interface.provides.keys().any(|known| known.0 == id.0);
            let scope = if provided {
                LockScope::Export
            } else {
                LockScope::View
            };
            self.name(scope, id.0)?;
        }
        for id in plan.policies.keys() {
            self.name(LockScope::Policy, id.0)?;
        }
        let sites = self.sites.values().copied().collect();
        if !executable_sites(plan).is_subset(&sites) {
            return Err(InvalidLock);
        }
        Ok(())
    }
}

/// A request reserves its effect, rule and entire response layout under
/// one relation number. Only these intrinsic layouts omit per-field locks.
pub fn fixed_response(plan: &ExecutablePlan, id: RelationId) -> bool {
    let Some(relation) = plan.relations.get(&id) else {
        return false;
    };
    if let Some(RuleDef {
        principal: RulePrincipal::Writer { scope, output, .. },
        ..
    }) = plan.rules.get(&RuleId(id.0))
    {
        return *scope == relation.scope
            && relation.fields.len() == 12
            && relation
                .fields
                .get(&FieldId(11))
                .is_some_and(|f| f.ty.ty == *output);
    }
    let Some(effect) = plan.effects.get(&EffectId(id.0)) else {
        return false;
    };
    let Some(rule) = plan.rules.get(&RuleId(id.0)) else {
        return false;
    };
    if effect.response != relation.row_type
        || relation.source != RelationSource::Stored
        || relation.scope != Scope::PerSpace
    {
        return false;
    }
    let dialog = match (&rule.trigger, effect.repeatable, relation.fields.len()) {
        (RuleTrigger::Change, false, 13) => true,
        (RuleTrigger::Demand { .. }, true, 11 | 12) => false,
        _ => return false,
    };
    relation
        .fields
        .iter()
        .enumerate()
        .all(|(i, (&field, slot))| {
            if field.0 as usize != i || slot.ty.optional != (i >= if dialog { 5 } else { 9 }) {
                return false;
            }
            let Some(ty) = plan.types.get(slot.ty.ty.0 as usize) else {
                return false;
            };
            if i == if dialog { 12 } else { 11 } {
                let TypeDef::Record { fields } = ty else {
                    return false;
                };
                let has = |key, optional, expected: TypeDef| {
                    fields.get(&key).is_some_and(|f| {
                        f.optional == optional && plan.types.get(f.ty.0 as usize) == Some(&expected)
                    })
                };
                return has(1, false, TypeDef::Bool)
                    && if dialog {
                        fields.len() == 2
                            && fields.get(&0).is_some_and(|f| {
                                !f.optional
                                    && matches!(
                                        plan.types.get(f.ty.0 as usize),
                                        Some(TypeDef::Array { .. })
                                    )
                            })
                    } else {
                        fields.len() == 3
                            && has(0, true, TypeDef::String)
                            && fields.get(&2).is_some_and(|f| f.optional)
                    };
            }
            let number = if dialog {
                matches!(i, 0 | 1 | 2 | 4 | 9 | 10)
            } else {
                matches!(i, 3 | 4 | 6 | 8 | 9)
            };
            *ty == if number { TypeDef::Int } else { TypeDef::Bytes }
        })
}

/// The exact locks from the stored and freshly compiled bundles.
#[derive(Clone, Copy)]
pub struct LockUpgradeInput<'a> {
    pub current: &'a LockSnapshot<'a>,
    pub candidate: &'a LockSnapshot<'a>,
}

/// One destination field computed from an ordered list of old fields.
/// Multiple destinations may share a source, and inputs may span relations.
/// The closed module's pure entry must include every positional parameter
/// in its result label. Optional slots use the corresponding optional type.
/// At execution the result inherits the join of all actual input labels,
/// including membership and branch labels, with no new integrity evidence.
pub struct MigrationFunction<'a> {
    pub module: &'a ExecutablePlan,
    pub function: FunctionId,
    pub inputs: Vec<FieldUse>,
}

/// Provider promises frozen at binding. Only the listed members and output
/// columns are demanded, even if the provider has since added others.
pub struct ConsumerContract<'a> {
    pub consumer: LineageId,
    pub bound: &'a PlanSchema<'a>,
    pub verbs: BTreeSet<VerbId>,
    pub views: BTreeMap<ViewId, BTreeSet<ExportFieldId>>,
    /// The columns that the consumer's own declaration accepts as offered, also
    /// where one can lack its value. The provider can then add and remove
    /// fields the consumer does not name.
    pub read: BTreeSet<(ViewId, ExportFieldId)>,
    pub queries: BTreeMap<ExportQueryId, BTreeSet<FieldId>>,
}

/// The plan that a loosened label is judged against.
#[derive(Clone, Copy, Default)]
pub enum LabelBasis<'a> {
    /// The installed plan. A label that the candidate loosens is refused,
    /// whether the source or the compiler loosened it.
    #[default]
    Installed,

    /// The installed plan's own source, compiled by the candidate's compiler
    /// (LIFE-96). A relation whose labels are looser than in the installed plan
    /// is accepted where none is looser than in this one, because then the
    /// compiler loosened them and not the new source. This applies only where
    /// an upgrade to this plan would itself be accepted (§8.15.12.1).
    ///
    /// The caller must know that the installed plan is a compile of that
    /// source. Whoever supplies the two separately could otherwise pair a
    /// strict plan with source that declares looser labels.
    Recompiled(&'a VerifiedPlan<'a>),
}

/// Inputs captured together for one upgrade event. A same-type change of
/// meaning or a split/merge is declared by supplying its destination mapping.
pub struct UpgradeCheckInput<'a> {
    pub current: &'a PlanSchema<'a>,
    pub candidate: &'a VerifiedPlan<'a>,
    pub locks: Option<LockUpgradeInput<'a>>,

    /// Decides only which loosened labels are refused. The work on existing
    /// rows always follows from `current`, the plan they were written under.
    pub labels: LabelBasis<'a>,

    pub migrations: BTreeMap<FieldUse, MigrationFunction<'a>>,
    pub consumers: &'a [ConsumerContract<'a>],
    pub upgraded_consumers: BTreeSet<LineageId>,
    /// Another pattern creates the instances and supplies some of their
    /// inputs. A list among those stays in use when this pattern drops it.
    pub created: bool,

    /// The function representation is part of the executable format (PLAN-13).
    pub max_supported_fn_version: u32,
}

impl<'a> UpgradeCheckInput<'a> {
    /// Starts an event with no migrations or existing bindings.
    pub fn new(
        current: &'a PlanSchema<'a>,
        candidate: &'a VerifiedPlan<'a>,
        locks: LockUpgradeInput<'a>,
    ) -> Self {
        Self {
            current,
            candidate,
            locks: Some(locks),
            labels: LabelBasis::Installed,
            migrations: BTreeMap::new(),
            consumers: &[],
            upgraded_consumers: BTreeSet::new(),
            created: false,
            max_supported_fn_version: 1,
        }
    }
}

/// Stable address of a schema change.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub enum Target {
    Relation(RelationId),
    Existence(RelationId),
    Field(RelationId, FieldId),
    Index(RelationId, SearchIndexId),
}

/// Work on existing rows. A tightened confidentiality label needs none, because
/// each read adds the installed declaration to the labels that a row stores.
/// A raised floor needs evidence that a row may lack (LABEL-53).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RowWork {
    NoRowRewrite,
    RequiresIntegrityVerification,
    RequiresTransformingMigration,
}

/// Default values for old rows take their declaration from the candidate.
/// Neither a constant nor an absent value carries principal integrity.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    AddedRelation,
    AddedField {
        default: Option<ConstantId>,
        floor: Option<PolicyId>,
    },
    BuildIndexInBackground,
    Renamed,
    RetiredForMaintenance,
    Transform,
    TightenedConfidentiality,
    RaisedIntegrityFloor,

    /// Only a runtime update can loosen a label. The looser declaration also
    /// applies to existing rows. A label that a row stores with its value,
    /// because the value came from other data, stays.
    LoosenedConfidentiality,
    LoosenedIntegrity,

    ReauthorizedWriters {
        before: Vec<WriterBinding>,
        after: Vec<WriterBinding>,
    },
}

/// Independent obligations may apply to the same target in a single event.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SchemaChange {
    pub target: Target,
    pub change: Change,
}

impl SchemaChange {
    /// Returns the row work required by this change, independent of other work.
    pub fn row_work(&self) -> RowWork {
        match self.change {
            Change::Transform => RowWork::RequiresTransformingMigration,
            Change::RaisedIntegrityFloor => RowWork::RequiresIntegrityVerification,
            Change::AddedRelation
            | Change::AddedField { .. }
            | Change::BuildIndexInBackground
            | Change::Renamed
            | Change::TightenedConfidentiality
            | Change::LoosenedConfidentiality
            | Change::LoosenedIntegrity
            | Change::ReauthorizedWriters { .. }
            | Change::RetiredForMaintenance => RowWork::NoRowRewrite,
        }
    }
}

/// Deterministic work list for the executor. Retired sites retain unread
/// state for the retention period. Their count is `retired_sites.len()`.
#[derive(Debug, Default, Eq, PartialEq)]
pub struct UpgradePlan {
    pub changes: Vec<SchemaChange>,

    /// The label changes among `changes` that the compiler made. The source
    /// made the others. Empty where the basis is the installed plan, which
    /// does not tell the two apart.
    pub by_runtime: Vec<SchemaChange>,

    /// Shared fields and lists that now name the current reader for the first
    /// time. That rule alone keeps nobody from a row.
    pub open_to_reader: Vec<Target>,

    pub kept_sites: BTreeSet<SiteId>,
    pub added_sites: BTreeSet<SiteId>,
    pub retired_sites: BTreeSet<SiteId>,
}

/// A static refusal leaves the whole event unapplied (LIFE-12).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum UpgradeRejection {
    LineageMismatch,
    InvalidLock,
    UnsupportedFunctionVersion(u32),
    MissingDefault(Target),
    IncompatibleTypeWithoutMigration(Target),
    InvalidMigrationFunction(Target),
    LoosenedConfidentiality(Target),
    LoosenedIntegrity(Target),
    ConsumerContractBroken(LineageId),
    /// Only a creation supplies this input, and existing instances lack it.
    MissingInput(InputId),
}

/// Compares verified schemas by permanent identity before any row is read.
/// The resulting changes can be previewed without authority. Installing them
/// requires admission of this exact transition at the writer (§8.15.12).
pub fn verify_upgrade(input: &UpgradeCheckInput<'_>) -> Result<UpgradePlan, UpgradeRejection> {
    let recompiled = match input.labels {
        LabelBasis::Installed => None,
        LabelBasis::Recompiled(plan) => {
            // The stored lock gives an identifier the same meaning in both.
            let locks = input.locks.ok_or(InvalidLock)?;
            let locks = LockUpgradeInput {
                current: locks.current,
                candidate: locks.current,
            };
            let mut update = UpgradeCheckInput::new(input.current, plan, locks);
            update.consumers = input.consumers;
            update.created = input.created;
            update.max_supported_fn_version = input.max_supported_fn_version;
            compare_plans(&update, Some(plan)).is_ok().then_some(plan)
        }
    };
    compare_plans(input, recompiled)
}

/// Compares the plans of `input`. `recompiled` decides which loosened labels
/// are refused.
fn compare_plans(
    input: &UpgradeCheckInput<'_>,
    recompiled: Option<&VerifiedPlan<'_>>,
) -> Result<UpgradePlan, UpgradeRejection> {
    let (old, new) = (input.current, input.candidate);
    if old.header.lineage != new.header.lineage {
        return Err(LineageMismatch);
    }
    let locks = input.locks.ok_or(InvalidLock)?;
    locks.candidate.check_extends(locks.current)?;
    locks.current.covers(old)?;
    locks.candidate.covers(new)?;
    if new.header.format_version > input.max_supported_fn_version {
        return Err(UnsupportedFunctionVersion(new.header.format_version));
    }
    for contract in input.consumers {
        if !input.upgraded_consumers.contains(&contract.consumer) && !contract.accepts(new) {
            return Err(ConsumerContractBroken(contract.consumer));
        }
    }
    if input.created
        && let Some(&id) = new
            .inputs
            .keys()
            .find(|id| needs_input(new, id) && !needs_input(old, id))
    {
        return Err(MissingInput(id));
    }
    let before: BTreeSet<_> = locks.current.sites.values().copied().collect();
    let after: BTreeSet<_> = locks.candidate.sites.values().copied().collect();
    let mut report = UpgradePlan {
        changes: Vec::new(),
        by_runtime: Vec::new(),
        open_to_reader: Vec::new(),
        kept_sites: before.intersection(&after).copied().collect(),
        added_sites: after.difference(&before).copied().collect(),
        retired_sites: before.difference(&after).copied().collect(),
    };
    let mut transformed = BTreeSet::new();
    for (dest, migration) in &input.migrations {
        transformed.insert(dest.relation);
        if !migration.valid(input, dest) {
            return Err(InvalidMigrationFunction(Target::Field(
                dest.relation,
                dest.field,
            )));
        }
    }
    for (&id, relation) in &old.relations {
        if !new.relations.contains_key(&id) {
            if input.created && locks.candidate.name(LockScope::Relation, id.0).is_ok() {
                continue;
            }
            locks.candidate.retired(id.0)?;
            report.push(Target::Relation(id), Change::RetiredForMaintenance);
            if !fixed_response(old, id) {
                for field in relation.fields.keys() {
                    locks.candidate.retired(field.0)?;
                }
            }
        }
    }
    let stored = StoredTypes::new(old, new);
    for &id in new.relations.keys() {
        let moved = transformed.contains(&id);
        report.relation(input, recompiled, locks, &stored, id, moved)?;
    }
    Ok(report)
}

/// Whether an instance runs only with a value that its creation supplied.
fn needs_input(plan: &PlanSchema<'_>, id: &InputId) -> bool {
    let Some(def) = plan.inputs.get(id) else {
        return false;
    };
    if def.default.is_some() || def.wish.is_some() {
        return false;
    }
    match &plan.types[def.ty.0 as usize] {
        TypeDef::Optional { .. } => false,
        // The engine derives these from the instance's own rows.
        TypeDef::Reference {
            kind: RefKind::Writable { .. } | RefKind::FieldRef { .. } | RefKind::Members { .. },
        } => false,
        _ => true,
    }
}

impl UpgradePlan {
    fn relation(
        &mut self,
        input: &UpgradeCheckInput<'_>,
        recompiled: Option<&VerifiedPlan<'_>>,
        locks: LockUpgradeInput<'_>,
        stored: &StoredTypes<'_>,
        id: RelationId,
        transformed: bool,
    ) -> Result<(), UpgradeRejection> {
        let (old, new) = (input.current, input.candidate);
        let relation = &new.relations[&id];
        let previous = old.relations.get(&id);
        let fixed = fixed_response(new, id);
        if let Some(base) = previous {
            if fixed != fixed_response(old, id) {
                return Err(InvalidLock);
            }
            self.rename(locks, Target::Relation(id), LockScope::Relation, id.0)?;
            judge_labels(input, recompiled, id)?;
            self.labels(input, recompiled, Target::Existence(id));
            self.labels(input, recompiled, Target::Relation(id));
            for field in base.fields.keys() {
                if !relation.fields.contains_key(field) {
                    locks.candidate.retired(field.0)?;
                    self.push(Target::Field(id, *field), Change::RetiredForMaintenance);
                }
            }
            for index in base.indexes.keys() {
                if !relation.indexes.contains_key(index) {
                    self.push(Target::Index(id, *index), Change::RetiredForMaintenance);
                }
            }
        } else {
            self.push(Target::Relation(id), Change::AddedRelation);
            if transformed {
                let p = &relation.policies;
                for (target, floor) in [
                    (Target::Relation(id), p.declared_floor),
                    (Target::Existence(id), p.existence),
                ] {
                    if !requires(None, policy(new, floor)) {
                        self.push(target, Change::RaisedIntegrityFloor);
                    }
                }
            }
        }
        let receives_rows = previous.is_some() || transformed;
        for (&field, slot) in &relation.fields {
            let target = Target::Field(id, field);
            let mapped = input.migrations.contains_key(&FieldUse {
                relation: id,
                field,
            });
            if let Some(base) = previous.and_then(|r| r.fields.get(&field)) {
                if !fixed {
                    self.rename(locks, target, LockScope::Fields(id), field.0)?;
                }
                self.labels(input, recompiled, target);
                let (before, after) = (base.ty.held(&old.types), slot.ty.held(&new.types));
                if !mapped
                    && (before.optional && !after.optional
                        || base.nested_path != slot.nested_path
                        || !stored.accepts(before.ty, after.ty))
                {
                    return Err(IncompatibleTypeWithoutMigration(target));
                }
            } else if receives_rows {
                if !mapped && slot.default.is_none() && !slot.ty.held(&new.types).optional {
                    return Err(MissingDefault(target));
                }
                if !mapped {
                    self.push(
                        target,
                        Change::AddedField {
                            default: slot.default,
                            floor: slot.floor,
                        },
                    );
                }
                // A default or transformed value gets the destination label
                // on first use. A floor alone supplies no writer evidence.
                // A row that has no value in the field claims nothing. The
                // value of a nested field can be there already.
                if (mapped || slot.default.is_some() || slot.nested_path.is_some())
                    && [slot.floor, slot.ty.requires_integrity]
                        .into_iter()
                        .any(|id| !requires(None, policy(new, id)))
                {
                    self.push(target, Change::RaisedIntegrityFloor);
                }
            }
            if mapped {
                self.push(target, Change::Transform);
            }
        }
        for (&index, def) in &relation.indexes {
            if previous.and_then(|r| r.indexes.get(&index)) != Some(def) {
                self.push(Target::Index(id, index), Change::BuildIndexInBackground);
            }
        }
        Ok(())
    }

    fn push(&mut self, target: Target, change: Change) {
        self.changes.push(SchemaChange { target, change });
    }

    fn rename(
        &mut self,
        locks: LockUpgradeInput<'_>,
        target: Target,
        scope: LockScope,
        id: u32,
    ) -> Result<(), UpgradeRejection> {
        if locks.current.name(scope, id)? != locks.candidate.name(scope, id)? {
            self.push(target, Change::Renamed);
        }
        Ok(())
    }

    /// Records the changes to the labels of a target that both the installed
    /// plan and the candidate have.
    fn labels(
        &mut self,
        input: &UpgradeCheckInput<'_>,
        recompiled: Option<&VerifiedPlan<'_>>,
        target: Target,
    ) {
        let total = label_changes(input.current, input.candidate, target);
        let source = recompiled
            .filter(|plan| Declared::of(plan, target).is_some())
            .map(|plan| label_changes(plan, input.candidate, target));
        if total.contains(&Change::TightenedConfidentiality)
            && names_current_reader(input.candidate, target)
            && !names_current_reader(input.current, target)
        {
            self.open_to_reader.push(target);
        }
        for change in total {
            let kind = std::mem::discriminant(&change);
            if source
                .as_ref()
                .is_some_and(|s| s.iter().all(|c| std::mem::discriminant(c) != kind))
            {
                self.by_runtime.push(SchemaChange {
                    target,
                    change: change.clone(),
                });
            }
            self.push(target, change);
        }
    }
}

/// Refuses a relation whose labels the source loosens. The relation and its
/// fields are judged together against one plan. A compiler can move a
/// restriction from a field to its relation, or replace one kind by another,
/// so a judgment that mixed two plans could accept labels that are weaker than
/// in both.
fn judge_labels(
    input: &UpgradeCheckInput<'_>,
    recompiled: Option<&VerifiedPlan<'_>>,
    id: RelationId,
) -> Result<(), UpgradeRejection> {
    let (Some(old), Some(new)) = (
        input.current.relations.get(&id),
        input.candidate.relations.get(&id),
    ) else {
        return Ok(());
    };
    let kept: Vec<_> = old
        .fields
        .keys()
        .copied()
        .filter(|field| new.fields.contains_key(field))
        .collect();
    let loosened = |plan: &ExecutablePlan| {
        [Target::Existence(id), Target::Relation(id)]
            .into_iter()
            .chain(kept.iter().map(|&field| Target::Field(id, field)))
            .find_map(|target| {
                label_changes(plan, input.candidate, target)
                    .into_iter()
                    .find_map(|change| match change {
                        Change::LoosenedConfidentiality => Some(LoosenedConfidentiality(target)),
                        Change::LoosenedIntegrity => Some(LoosenedIntegrity(target)),
                        _ => None,
                    })
            })
    };
    let Some(refusal) = loosened(input.current) else {
        return Ok(());
    };
    if let Some(plan) = recompiled
        && let Some(relation) = plan.relations.get(&id)
        && kept.iter().all(|field| relation.fields.contains_key(field))
    {
        return loosened(plan).map_or(Ok(()), Err);
    }
    Err(refusal)
}

/// How the labels of stored rows differ between two plans.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum LabelDifference {
    /// Every label is as strict as before.
    None,

    /// Some labels are stricter, and none is looser.
    Stricter,

    /// At least one label is looser.
    Looser,
}

/// Compares how strict the labels of stored rows are. A host uses it to prepare
/// `LabelBasis::Recompiled` only where the comparison can depend on it.
pub fn label_difference(old: &ExecutablePlan, new: &ExecutablePlan) -> LabelDifference {
    let targets = old.relations.iter().flat_map(|(&r, relation)| {
        [Target::Existence(r), Target::Relation(r)]
            .into_iter()
            .chain(relation.fields.keys().map(move |&f| Target::Field(r, f)))
    });
    targets
        .flat_map(|target| label_changes(old, new, target))
        .map(|change| match change {
            Change::LoosenedConfidentiality | Change::LoosenedIntegrity => LabelDifference::Looser,
            Change::ReauthorizedWriters { .. } => LabelDifference::None,
            _ => LabelDifference::Stricter,
        })
        .max()
        .unwrap_or(LabelDifference::None)
}

/// Lists each kind of change to the labels of one target once. Empty where
/// either plan lacks the target.
fn label_changes(old: &ExecutablePlan, new: &ExecutablePlan, target: Target) -> Vec<Change> {
    Declared::of(old, target)
        .zip(Declared::of(new, target))
        .map_or_else(Vec::new, |(old, new)| old.changes(&new, target))
}

/// The policies that a plan declares for stored rows at one target.
struct Declared<'a> {
    plan: &'a ExecutablePlan,
    policies: Vec<Option<&'a PolicyDef>>,

    /// Compared apart, because an owner may replace one writer by another.
    writers: Option<&'a PolicyDef>,
}

impl<'a> Declared<'a> {
    fn of(plan: &'a ExecutablePlan, target: Target) -> Option<Self> {
        let (Target::Relation(r)
        | Target::Existence(r)
        | Target::Field(r, _)
        | Target::Index(r, _)) = target;
        let relation = plan.relations.get(&r)?;
        let p = &relation.policies;
        let (policies, writers) = match target {
            Target::Existence(_) => (vec![p.existence], None),
            Target::Relation(_) => (
                vec![
                    p.declared_floor,
                    p.write_ceiling,
                    p.authorship,
                    p.represented_principal,
                ],
                p.authorized_writers,
            ),
            Target::Field(_, field) => {
                let slot = relation.fields.get(&field)?;
                (
                    vec![slot.floor, slot.ty.requires_integrity],
                    slot.write_ceiling,
                )
            }
            Target::Index(..) => return None,
        };
        Some(Self {
            plan,
            policies: policies.into_iter().map(|id| policy(plan, id)).collect(),
            writers: policy(plan, writers),
        })
    }

    fn changes(&self, next: &Self, target: Target) -> Vec<Change> {
        let mut pairs: Vec<_> = self
            .policies
            .iter()
            .copied()
            .zip(next.policies.iter().copied())
            .collect();
        let mut changes = Vec::new();
        let mut unauthorized = false;
        let residual;
        if let (Some(old), Some(new)) = (self.writers, next.writers)
            && let Some(found) = writers::compare(self.plan, next.plan, target, old, new)
        {
            changes.extend(found.change);
            unauthorized = found.unauthorized;
            residual = (found.before, found.after);
            pairs.push((Some(&residual.0), Some(&residual.1)));
        } else {
            pairs.push((self.writers, next.writers));
        }
        pairs.retain(|(old, new)| old != new);
        fn confidentiality(policy: Option<&PolicyDef>) -> Option<&Confidentiality> {
            policy.map(|p| &p.confidentiality)
        }
        let restricts = |old, new| restricts(confidentiality(old), confidentiality(new));
        for (found, change) in [
            (
                pairs.iter().any(|&(old, new)| !restricts(old, new)),
                Change::LoosenedConfidentiality,
            ),
            (
                unauthorized || pairs.iter().any(|&(old, new)| !requires(new, old)),
                Change::LoosenedIntegrity,
            ),
            (
                pairs.iter().any(|&(old, new)| !restricts(new, old)),
                Change::TightenedConfidentiality,
            ),
            (
                pairs.iter().any(|&(old, new)| !requires(old, new)),
                Change::RaisedIntegrityFloor,
            ),
        ] {
            if found {
                changes.push(change);
            }
        }
        changes
    }
}

/// Whether a shared field or list names the current reader in any clause.
/// State of one person or of one session has no other reader.
fn names_current_reader(plan: &ExecutablePlan, target: Target) -> bool {
    let (relation, field) = match target {
        Target::Relation(r) | Target::Existence(r) | Target::Index(r, _) => (r, None),
        Target::Field(r, field) => (r, Some(field)),
    };
    let scoped = field.is_some_and(|field| {
        let column = FieldUse { relation, field };
        plan.interface.field_scopes.contains_key(&column)
    });
    let Some(relation) = plan
        .relations
        .get(&relation)
        .filter(|relation| relation.scope == Scope::PerSpace && !scoped)
    else {
        return false;
    };
    let id = match target {
        Target::Existence(_) => relation.policies.existence,
        Target::Relation(_) => relation.policies.declared_floor,
        Target::Field(..) => field.and_then(|field| relation.fields.get(&field)?.floor),
        Target::Index(..) => None,
    };
    policy(plan, id)
        .into_iter()
        .flat_map(|policy| &policy.confidentiality.clauses)
        .any(names_actor)
}

fn names_actor(clause: &PolicyClause) -> bool {
    clause.alternatives.iter().any(|atom| {
        atom.parameters.iter().any(|parameter| {
            matches!(
                parameter,
                AtomParameter::Context {
                    value: ContextValue::Principal
                }
            )
        })
    })
}

// The kernel compares atoms by equality except for absolute expiry. Intern
// opaque IR atoms together so guards, parameters and evidence all participate.
fn restricts(old: Option<&Confidentiality>, new: Option<&Confidentiality>) -> bool {
    let mut symbols = BTreeMap::new();
    let mut clauses = |policy: Option<&Confidentiality>| -> kernel::Confidentiality {
        policy
            .into_iter()
            .flat_map(|p| &p.clauses)
            .map(|clause| {
                clause
                    .alternatives
                    .iter()
                    .map(|atom| {
                        if atom.kind == atom_kind::EXPIRES
                            && atom.guards.is_empty()
                            && atom.evidence.is_empty()
                            && let [AtomParameter::Time { ticks }] = atom.parameters.as_slice()
                            && let Ok(time) = u64::try_from(*ticks)
                        {
                            return kernel::Atom::Expires(time);
                        }
                        let next = symbols.len();
                        kernel::Atom::User(symbols.entry(atom.clone()).or_insert(next).to_string())
                    })
                    .collect()
            })
            .collect()
    };
    kernel::is_more_restrictive_cnf(&clauses(old), &clauses(new))
}

// A requirement holds if every way of satisfying the proposed floor
// satisfies it. Keep disjunctions factored to avoid expanding a policy.
fn implies(proposed: &IntegrityExpr, required: &IntegrityExpr) -> bool {
    use IntegrityExpr::*;
    if proposed == required {
        return true;
    }
    match (proposed, required) {
        (_, None) => true,
        (Atom { atom: proposed }, Atom { atom: required }) => proposed.implies(required),
        (_, All { terms }) => terms.iter().all(|term| implies(proposed, term)),
        (Any { terms }, _) => terms.iter().all(|term| implies(term, required)),
        // Descend one side at a time. Trying both decompositions at
        // every level would revisit the same pairs exponentially.
        (All { terms }, Any { .. }) if terms.len() == 1 => implies(&terms[0], required),
        (_, Any { terms }) => terms.iter().any(|term| implies(proposed, term)),
        (All { terms }, _) => terms.iter().any(|term| implies(term, required)),
        _ => false,
    }
}

fn requires(proposed: Option<&PolicyDef>, required: Option<&PolicyDef>) -> bool {
    let Some(required) = required else {
        return true;
    };
    implies(
        proposed.map_or(&IntegrityExpr::None, |p| &p.integrity),
        &required.integrity,
    ) && required
        .authorship
        .as_ref()
        .is_none_or(|a| proposed.and_then(|p| p.authorship.as_ref()) == Some(a))
        && required
            .represented_principal
            .as_ref()
            .is_none_or(|a| proposed.and_then(|p| p.represented_principal.as_ref()) == Some(a))
        && requires_writers(proposed, required.authorized_writers.as_ref())
}

// A predecessor's handler-only gesture is implied by a named gesture for
// that handler. Project only for the old comparison. A supplied reference
// retains the complete contract even when the local writers can change.
fn requires_writers(proposed: Option<&PolicyDef>, required: Option<&Confidentiality>) -> bool {
    let writers = proposed.and_then(|p| p.authorized_writers.as_ref());
    let Some(required) = required else {
        return true;
    };
    let old = required
        .clauses
        .iter()
        .flat_map(|c| &c.alternatives)
        .filter(|a| a.kind == atom_kind::REVIEWED_HANDLER && a.parameters.len() == 1)
        .collect::<BTreeSet<_>>();
    if old.is_empty() {
        return restricts(Some(required), writers);
    }
    let Some(writers) = writers else { return false };
    let field = proposed.is_some_and(|p| p.condition(atom_kind::UI_ACTION).is_some());
    let mut implied = writers.clone();
    for clause in &writers.clauses {
        let alternatives = clause
            .alternatives
            .iter()
            .map(|atom| {
                let mut general = atom.clone();
                if atom
                    .writer()
                    .is_some_and(|(_, pair)| pair.is_some() || field)
                {
                    general.kind = atom_kind::REVIEWED_HANDLER;
                    general.parameters.truncate(1);
                    if old.contains(&general) {
                        return general;
                    }
                }
                atom.clone()
            })
            .collect();
        implied.clauses.insert(PolicyClause { alternatives });
    }
    restricts(Some(required), Some(&implied))
}

fn executable_sites(plan: &ExecutablePlan) -> BTreeSet<SiteId> {
    let mut sites: BTreeSet<_> = plan.sub_plans.values().map(|sub| sub.site).collect();
    sites.extend(plan.interface.collection_read_sites.keys());
    sites.extend(plan.interface.relation_work_sites.keys());
    for relation in plan.relations.values() {
        for index in relation.indexes.values() {
            if let IndexDef::Text { site, .. }
            | IndexDef::Vector { site, .. }
            | IndexDef::Search { site, .. } = index
            {
                sites.insert(*site);
            }
        }
    }
    for query in plan.queries.values() {
        for node in &query.nodes {
            match &node.operator {
                // A member scan preserves the source entry ID and mints no derived key.
                op if plan.member_scan(op).is_some() => {}
                Operator::Join { site, .. }
                | Operator::Group { site, .. }
                | Operator::FirstRows { site, .. }
                | Operator::Distinct { site, .. }
                | Operator::ApplyWithArguments { site, .. }
                | Operator::IndexedSearch { site, .. }
                | Operator::Map {
                    sub_key: Some(SubKey { site, .. }),
                    ..
                } => {
                    sites.insert(*site);
                }
                _ => {}
            }
        }
    }
    for function in &plan.functions {
        function.body.operations(&mut |op| {
            if let Operation::RowCreate { site, .. } = op {
                sites.insert(*site);
            }
        });
    }
    sites
}

impl MigrationFunction<'_> {
    fn valid(&self, input: &UpgradeCheckInput<'_>, dest: &FieldUse) -> bool {
        let Ok(module) = verify_plan(self.module) else {
            return false;
        };
        let Some(function) = module.functions.get(self.function.0 as usize) else {
            return false;
        };
        let TypeDef::Signature { parameters, result } =
            &module.types[function.signature.0 as usize]
        else {
            return false;
        };
        if module.header.format_version > input.max_supported_fn_version
            || self.inputs.is_empty()
            || self.inputs.len() != parameters.len()
            || !field_matches(input.candidate, dest, &module, *result)
            || !self
                .inputs
                .iter()
                .zip(parameters)
                .all(|(src, &ty)| field_matches(input.current, src, &module, ty))
        {
            return false;
        }
        // The plan verifier permits pure queries. A migration is closed over
        // its declared inputs, including in every reachable helper.
        let mut seen = BTreeSet::new();
        let mut pending = vec![self.function];
        while let Some(id) = pending.pop() {
            if !seen.insert(id) {
                continue;
            }
            let f = &module.functions[id.0 as usize];
            if f.kind != FunctionKind::Pure || f.effects != EffectSummary::default() {
                return false;
            }
            let mut ambient = false;
            f.body.operations(&mut |op| {
                ambient |= matches!(
                    op,
                    Operation::Embedding { .. }
                        | Operation::ReasonOf { .. }
                        | Operation::Context { .. }
                        | Operation::RequireIntegrity { .. }
                        | Operation::PrincipalOf { .. }
                        | Operation::Library {
                            op: LibraryOpId::SPACE_MEMBERS | LibraryOpId::VIEWER_MEMBERS,
                            ..
                        }
                        | Operation::MyRole { .. }
                        | Operation::LabelMeets { .. }
                        | Operation::PatternRef { .. }
                        | Operation::Query { .. }
                        | Operation::RowGet { .. }
                        | Operation::RowExists { .. }
                        | Operation::RowSeek { .. }
                        | Operation::RowScan { .. }
                        | Operation::RowProbe { .. }
                        | Operation::RowResolve { .. }
                        | Operation::FieldGet { .. }
                        | Operation::TextSearch { .. }
                        | Operation::Nearest { .. }
                        | Operation::QueryRef { .. }
                        | Operation::OutputRead { .. }
                        | Operation::CollectionRead { .. }
                        | Operation::CollectionPointRead { .. }
                );
            });
            if ambient {
                return false;
            }
            pending.extend(&f.calls);
        }
        let covers = |expr: &LabelExpr| {
            let mut inputs = BTreeSet::new();
            migration_label(expr, &module, &mut inputs) && inputs.len() == parameters.len()
        };
        covers(&function.result_label)
            && module
                .labels
                .get(&LabelTarget::FunctionResult {
                    function: self.function,
                })
                .is_none_or(covers)
    }
}

fn field_matches(
    plan: &PlanSchema<'_>,
    field: &FieldUse,
    module: &VerifiedPlan<'_>,
    mut ty: TypeId,
) -> bool {
    let Some(slot) = plan
        .relations
        .get(&field.relation)
        .and_then(|r| r.fields.get(&field.field))
    else {
        return false;
    };
    if slot.ty.optional {
        let TypeDef::Optional { value } = module.types[ty.0 as usize] else {
            return false;
        };
        ty = value;
    }
    plan.accepts_export(slot.ty.ty, module, ty)
}

// Every input must occur in the result join, even for a constant result.
// Additional declarations may restrict readers but cannot supply evidence.
fn migration_label(
    expr: &LabelExpr,
    module: &VerifiedPlan<'_>,
    inputs: &mut BTreeSet<ParameterId>,
) -> bool {
    match expr {
        LabelExpr::Param { parameter } => {
            inputs.insert(*parameter);
            true
        }
        LabelExpr::Join { terms } => terms
            .iter()
            .all(|term| migration_label(term, module, inputs)),
        LabelExpr::Declared { policy } => {
            let p = &module.policies[policy];
            p.integrity == IntegrityExpr::None
                && p.authorship.is_none()
                && p.represented_principal.is_none()
                && p.authorized_writers.is_none()
        }
        _ => false,
    }
}

/// The arguments of one verb in one plan.
#[derive(Clone, Copy, Debug)]
pub struct Arguments<'a> {
    pub row: TypeId,

    /// The names in the order of the numbers. `None` stands for a plan that
    /// was compiled before plans stated them, and for a verb without arguments
    /// the list is empty.
    pub names: Option<&'a [Text]>,
}

impl<'a> Arguments<'a> {
    /// The arguments of a row for which the plan states no names.
    pub fn unnamed(row: TypeId) -> Self {
        Self { row, names: None }
    }

    /// The arguments of a verb that `plan` exports.
    pub fn exported(plan: &'a ExecutablePlan, verb: VerbId) -> Option<Self> {
        let interface = &plan.interface;
        let row = interface.verbs.get(&verb)?.argument_row_type;
        Some(Self::stated(plan, row, interface.verb_arguments.get(&verb)))
    }

    fn stated(plan: &'a ExecutablePlan, row: TypeId, names: Option<&'a Vec<Text>>) -> Self {
        // A plan states no names for a verb without arguments.
        let none = matches!(
            plan.types.get(row.0 as usize),
            Some(TypeDef::Row { fields }) if fields.is_empty()
        );
        let names = names.map(Vec::as_slice);
        Self {
            row,
            names: names.or(none.then(Default::default)),
        }
    }

    /// The arguments of a handler, with their names where it is a verb.
    pub fn received(plan: &'a ExecutablePlan, handler: HandlerId) -> Option<Self> {
        let handler = plan.handlers.get(&handler)?;
        let exported = handler.exported_verb;
        let exported = exported.and_then(|verb| Self::exported(plan, verb));
        Some(exported.unwrap_or(Self::unnamed(handler.argument_row_type)))
    }

    /// The arguments of a verb in an interface that `plan` requires.
    pub fn required(plan: &'a ExecutablePlan, id: InterfaceId, verb: VerbId) -> Option<Self> {
        let interface = &plan.interface;
        let row = interface.requires.get(&id)?.verbs.get(&verb)?;
        let names = interface.member_arguments.get(&id);
        let names = names.and_then(|verbs| verbs.get(&verb));
        Some(Self::stated(plan, row.argument_row_type, names))
    }

    /// Returns the number in `received` of the argument that `self` calls
    /// `id`. A number belongs to one plan, so the two plans match by name
    /// (XSPACE-38). Where one of them states no names, both have to use one
    /// number, because nothing else says which argument is meant.
    pub fn slot(&self, id: FieldId, received: &Arguments<'_>) -> Option<FieldId> {
        let (Some(names), Some(others)) = (self.names, received.names) else {
            return Some(id);
        };
        let name = names.get(id.0 as usize)?;
        let slot = others.iter().position(|other| other == name)?;
        Some(FieldId(slot as u32))
    }
}

/// Checks a connection when either plan is updated (XSPACE-37). One that fits
/// by numbers alone stays, although a call through it that does not fit by name
/// is refused. A save would otherwise fail because of another pattern.
pub fn keeps_arguments(
    old: &PlanSchema<'_>,
    sent: Arguments<'_>,
    next: &PlanSchema<'_>,
    received: Arguments<'_>,
) -> bool {
    let [from, to] = [sent, received].map(|side| Arguments::unnamed(side.row));
    accepts_arguments(old, sent, next, received) || accepts_arguments(old, from, next, to)
}

/// Checks that a handler accepts every argument the caller can supply.
pub fn accepts_arguments(
    old: &PlanSchema<'_>,
    sent: Arguments<'_>,
    next: &PlanSchema<'_>,
    received: Arguments<'_>,
) -> bool {
    accepts_arguments_with(old, sent, next, received, |other, ty| {
        present(other, ty)
            && evidence(next, other, old, ty)
            && next.accepts_argument(other.ty, old, ty.ty)
    })
}

/// Matches the arguments and their presence requirements. `accepts` compares the
/// type that an argument of the handler has with the one that is sent.
pub fn accepts_arguments_with(
    old: &PlanSchema<'_>,
    sent: Arguments<'_>,
    next: &PlanSchema<'_>,
    received: Arguments<'_>,
    accepts: impl Fn(&FieldType, &FieldType) -> bool,
) -> bool {
    let (TypeDef::Row { fields: args }, TypeDef::Row { fields: accepted }) = (
        &old.types[sent.row.0 as usize],
        &next.types[received.row.0 as usize],
    ) else {
        return false;
    };
    let supplied: Option<BTreeSet<_>> = args
        .iter()
        .map(|(&id, ty)| {
            let slot = sent.slot(id, &received)?;
            let other = accepted.get(&slot)?;
            ((other.optional || !ty.optional) && accepts(other, ty)).then_some(slot)
        })
        .collect();
    supplied.is_some_and(|supplied| {
        accepted
            .iter()
            .all(|(id, ty)| ty.optional || supplied.contains(id))
    })
}

/// Checks that an exported verb still admits the same callers.
pub fn same_callers(old: &PlanSchema<'_>, next: &PlanSchema<'_>, id: VerbId) -> bool {
    let (Some(a), Some(b)) = (old.interface.verbs.get(&id), next.interface.verbs.get(&id)) else {
        return false;
    };
    let limited = |plan: &PlanSchema<'_>, handler| {
        (
            plan.interface.owner_handlers.contains(&handler),
            plan.interface.sender_handlers.contains(&handler),
        )
    };
    limited(old, a.handler) == limited(next, b.handler)
        && policy(old, a.caller_requirements) == policy(next, b.caller_requirements)
}

impl ConsumerContract<'_> {
    /// Checks the recorded provider-side identifiers after binding (XSPACE-37).
    pub fn accepts(&self, next: &PlanSchema<'_>) -> bool {
        let old = self.bound;
        old.header.lineage == next.header.lineage
            && self.verbs.iter().all(|id| {
                let (Some(a), Some(b)) =
                    (old.interface.verbs.get(id), next.interface.verbs.get(id))
                else {
                    return false;
                };
                let (Some(sent), Some(received)) = (
                    Arguments::exported(old, *id),
                    Arguments::exported(next, *id),
                ) else {
                    return false;
                };
                keeps_arguments(old, sent, next, received)
                    && old.accepts_export(a.result, next, b.result)
                    && same_callers(old, next, *id)
            })
            && self.views.iter().all(|(id, columns)| {
                let (Some(a), Some(b)) = (
                    old.interface.outputs.get(id),
                    next.interface.outputs.get(id),
                ) else {
                    return false;
                };
                columns.iter().all(|column| {
                    let (Some(x), Some(y)) = (a.fields.get(column), b.fields.get(column)) else {
                        return false;
                    };
                    let read = self.read.contains(&(*id, *column));
                    evidence(old, &x.ty, next, &y.ty)
                        && (read
                            || present(&x.ty, &y.ty) && old.accepts_export(x.ty.ty, next, y.ty.ty))
                        && same_column_label(
                            old,
                            old.views[id].query,
                            x.field,
                            next,
                            next.views[id].query,
                            y.field,
                        )
                }) && same_label(old, &a.label, next, &b.label)
                    && same_query(old, old.views[id].query, next, next.views[id].query)
            })
            && self.queries.iter().all(|(id, columns)| {
                let (Some(a), Some(b)) = (
                    old.interface.queries.get(id),
                    next.interface.queries.get(id),
                ) else {
                    return false;
                };
                query_fits(old, a.query, next, b.query, columns)
            })
    }
}

/// Checks a bound query by its execution address and projected provider columns.
pub fn query_fits(
    old: &PlanSchema<'_>,
    from: QueryId,
    next: &PlanSchema<'_>,
    to: QueryId,
    columns: &BTreeSet<FieldId>,
) -> bool {
    let (Some(a), Some(b)) = (old.queries.get(&from), next.queries.get(&to)) else {
        return false;
    };
    let (TypeDef::Row { fields: x }, TypeDef::Row { fields: y }) = (
        &old.types[a.output.row_type.0 as usize],
        &next.types[b.output.row_type.0 as usize],
    ) else {
        return false;
    };
    columns.iter().all(|id| {
        let (Some(x), Some(y)) = (x.get(id), y.get(id)) else {
            return false;
        };
        accepts_field(old, x, next, y) && same_column_label(old, from, *id, next, to, *id)
    }) && same_query(old, from, next, to)
}

fn policy(plan: &ExecutablePlan, id: Option<PolicyId>) -> Option<&PolicyDef> {
    id.map(|id| &plan.policies[&id])
}

/// Checks a projected field, including optionality and integrity requirements.
pub fn accepts_field(
    reader: &PlanSchema<'_>,
    wanted: &FieldType,
    writer: &PlanSchema<'_>,
    actual: &FieldType,
) -> bool {
    present(wanted, actual)
        && evidence(reader, wanted, writer, actual)
        && reader.accepts_export(wanted.ty, writer, actual.ty)
}

/// Whether a value is present wherever the reader needs one.
fn present(wanted: &FieldType, actual: &FieldType) -> bool {
    wanted.optional || !actual.optional
}

fn evidence(
    reader: &PlanSchema<'_>,
    wanted: &FieldType,
    writer: &PlanSchema<'_>,
    actual: &FieldType,
) -> bool {
    requires(
        policy(writer, actual.requires_integrity),
        policy(reader, wanted.requires_integrity),
    )
}

fn same_label(a: &ExecutablePlan, x: &LabelExpr, b: &ExecutablePlan, y: &LabelExpr) -> bool {
    match (x, y) {
        (LabelExpr::Declared { policy: p }, LabelExpr::Declared { policy: q }) => {
            a.policies[p] == b.policies[q]
        }
        (LabelExpr::Join { terms: t }, LabelExpr::Join { terms: u }) => {
            t.len() == u.len() && t.iter().zip(u).all(|(x, y)| same_label(a, x, b, y))
        }
        _ => x == y,
    }
}

fn same_column_label(
    old: &ExecutablePlan,
    from: QueryId,
    x: FieldId,
    new: &ExecutablePlan,
    to: QueryId,
    y: FieldId,
) -> bool {
    fn label(plan: &ExecutablePlan, query: QueryId, field: FieldId) -> &LabelExpr {
        let node = plan.queries[&query].output.node;
        plan.labels
            .get(&LabelTarget::OperatorColumn { query, node, field })
            .unwrap_or(&LabelExpr::Dynamic)
    }
    same_label(old, label(old, from, x), new, label(new, to, y))
}

/// Compares permanent parameter identities and sources across local type tables.
pub fn same_parameters(
    old: &PlanSchema<'_>,
    before: &[Parameter],
    new: &PlanSchema<'_>,
    after: &[Parameter],
) -> bool {
    before.len() == after.len()
        && before.iter().zip(after).all(|(x, y)| {
            x.id == y.id && x.source == y.source && old.accepts_export(x.ty, new, y.ty)
        })
}

/// Compares what a caller passes to a query. The core binds the other parameters
/// (PLAN-21), such as a list that the plan of the query has itself.
fn same_arguments(
    old: &PlanSchema<'_>,
    before: &QueryDef,
    new: &PlanSchema<'_>,
    after: &QueryDef,
) -> bool {
    let [before, after] = [before, after].map(|query| {
        let parameters = query.parameters.iter();
        let passed = parameters.filter(|p| p.source == ParameterSource::Caller);
        passed.cloned().collect::<Vec<_>>()
    });
    same_parameters(old, &before, new, &after)
}

/// The order of the rows is not part of the contract (XSPACE-37).
fn same_query(old: &PlanSchema<'_>, from: QueryId, new: &PlanSchema<'_>, to: QueryId) -> bool {
    let (a, b) = (&old.queries[&from], &new.queries[&to]);
    a.row_set_mode == b.row_set_mode
        && same_arguments(old, a, new, b)
        && same_identity(old, a, new, b)
}

/// Compares what identifies the rows of two queries. A row that comes from a
/// stored one has its identity, whichever step of the query reads it. If a union
/// has the row again, that one gets a new identity when the step moves. A
/// computed key is compared by its type. The numbers of steps and functions move
/// when the pattern changes elsewhere.
fn same_identity(old: &PlanSchema<'_>, a: &QueryDef, new: &PlanSchema<'_>, b: &QueryDef) -> bool {
    use ElementIdentity::*;
    let reads = |plan: &PlanSchema<'_>, query: &QueryDef, node: &NodeId| {
        query.nodes.get(node.0 as usize).is_some_and(|node| {
            matches!(
                node.operator,
                Operator::Scan { .. }
                    | Operator::PointRead { .. }
                    | Operator::CollectionPointRead { .. }
                    | Operator::Input { .. }
                    | Operator::Union { .. }
            ) || plan.member_scan(&node.operator).is_some()
        })
    };
    let same_key = |x: &FunctionId, y: &FunctionId| {
        let made = |plan: &PlanSchema<'_>, id: &FunctionId| {
            let signature = plan.functions.get(id.0 as usize)?.signature;
            match plan.types.get(signature.0 as usize)? {
                TypeDef::Signature { result, .. } => Some(*result),
                _ => None,
            }
        };
        made(old, x)
            .zip(made(new, y))
            .is_some_and(|(x, y)| old.accepts_export(x, new, y) && new.accepts_export(y, old, x))
    };
    match (&a.identity, &b.identity) {
        (Input { from: x }, Input { from: y }) => x == y || reads(old, a, x) && reads(new, b, y),
        (Group { key: x, site: s }, Group { key: y, site: t })
        | (Distinct { key: x, site: s }, Distinct { key: y, site: t }) => s == t && same_key(x, y),
        (
            SubKey {
                from: v,
                key: x,
                site: s,
            },
            SubKey {
                from: w,
                key: y,
                site: t,
            },
        ) => v == w && s == t && same_key(x, y),
        (x, y) => x == y,
    }
}
