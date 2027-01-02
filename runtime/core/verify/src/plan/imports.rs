//! Checks the types of bindings across separately interned plan schemas.

use std::collections::BTreeMap;

use super::{
    reasons::*,
    schema::{contract, scan_work},
    *,
};
use crate::upgrade::{Arguments, accepts_arguments};

impl<'a> Schema<'a> {
    pub fn imported(&self, hash: PlanHash) -> Check<&'a ExecutablePlan> {
        self.imports.get(&hash).copied().ok_or(UnknownPlan(hash))
    }

    pub fn import_type(&self, local: TypeId, imported: &ExecutablePlan, remote: TypeId) -> Check {
        require(
            self.matches_import(local, imported, remote)?,
            InvalidBinding,
        )
    }

    /// Checks a value of this plan that fills an input of `imported`. That plan
    /// asks for the type, so it sends the events of a verb in it.
    pub fn export_type(&self, given: TypeId, imported: &ExecutablePlan, asked: TypeId) -> Check {
        let mut seen = TypePairs::new();
        let (asked, given) = ((imported, asked), (self.plan, given));
        let named = !self.predecessor;
        require(
            compatible_unless(
                &mut seen,
                References::Whole,
                self.budget,
                asked,
                given,
                named,
            )?,
            InvalidBinding,
        )
    }

    /// Returns false for incompatible shapes so the caller can try the
    /// next candidate. Invalid IDs and exhausted budgets stop the search.
    pub fn matches_import(
        &self,
        local: TypeId,
        imported: &ExecutablePlan,
        remote: TypeId,
    ) -> Check<bool> {
        // A stored plan can come from a compiler that gave a tuple and a record
        // one type. It is only compared, so its names need not match.
        let named = !self.predecessor;
        let mut seen = TypePairs::new();
        compatible_unless(
            &mut seen,
            References::Whole,
            self.budget,
            (self.plan, local),
            (imported, remote),
            named,
        )
    }

    /// Checks the first rows that a creation writes into a list of the new
    /// instance (DATA-32). The argument is a record whose only key is the
    /// list's relation, and each row names its columns by permanent ID.
    /// The writer check of a restricted list belongs to its own handlers.
    pub fn first_rows(
        &self,
        argument: &PlanTable<u32, FieldType>,
        imported: &ExecutablePlan,
        row_type: TypeId,
    ) -> Check<RelationId> {
        let mut lists = argument.iter();
        let (Some((&id, list)), None) = (lists.next(), lists.next()) else {
            return Err(InvalidBinding);
        };
        let id = RelationId(id);
        let relation = imported.relations.get(&id).ok_or(UnknownRelation(id))?;
        let TypeDef::Array { element } = self.ty(list.ty)? else {
            return Err(InvalidBinding);
        };
        let TypeDef::Record { fields } = self.ty(*element)? else {
            return Err(InvalidBinding);
        };
        self.charge(relation.fields.len())?;
        require(
            !list.optional
                && relation.row_type == row_type
                && relation.kind == RowKind::Record
                && relation.scope == Scope::PerSpace
                && relation.source == RelationSource::Stored
                && relation.owner_column.is_none()
                && relation.policies == RelationPolicies::default()
                && fields.len() == relation.fields.len(),
            InvalidBinding,
        )?;
        for ((&slot, field), (&column, def)) in fields.iter().zip(&relation.fields) {
            require(
                slot == column.0
                    && field.optional == def.ty.optional
                    && field.requires_integrity.is_none()
                    && def.ty.requires_integrity.is_none()
                    && def.storage == StorageClass::Column
                    && def.nested_path.is_none()
                    && def.floor.is_none()
                    && def.write_ceiling.is_none()
                    && imported.is_data(def.ty.ty)
                    && !imported.interface.field_scopes.contains_key(&FieldUse {
                        relation: id,
                        field: column,
                    }),
                InvalidBinding,
            )?;
            self.import_type(field.ty, imported, def.ty.ty)?;
        }
        Ok(id)
    }

    pub fn instance_interface(&self, target: &SubPlanTarget, id: InterfaceId) -> Check {
        let expected = self.interface(id)?;
        match *target {
            SubPlanTarget::Reference { interface } => {
                require(interface == id, InvalidReferenceKind)
            }
            SubPlanTarget::Plan { hash } => {
                let remote = self.imported(hash)?;
                require(text_contract_fits(self.plan, remote, id), InvalidBinding)?;
                let provided = remote
                    .interface
                    .provides
                    .get(&id)
                    .ok_or(UnknownInterface(id))?;
                for (ours, theirs) in [
                    (&expected.inputs, &provided.inputs),
                    (&expected.outputs, &provided.outputs),
                ] {
                    for (field, expected) in ours {
                        let provided = theirs.get(field).ok_or(UnknownField(FieldId(field.0)))?;
                        require(expected.ty.optional == provided.ty.optional, InvalidBinding)?;
                        self.import_type(expected.ty.ty, remote, provided.ty.ty)?;
                    }
                }
                for (&id, expected) in &expected.queries {
                    let provided = provided
                        .queries
                        .get(&id)
                        .ok_or(UnknownQuery(QueryId(id.0)))?;
                    require(
                        expected.parameters.len() == provided.parameters.len(),
                        InvalidBinding,
                    )?;
                    for (expected, provided) in expected.parameters.iter().zip(&provided.parameters)
                    {
                        require(
                            expected.id == provided.id && expected.source == provided.source,
                            InvalidBinding,
                        )?;
                        self.import_type(expected.ty, remote, provided.ty)?;
                    }
                    self.import_type(expected.row_type, remote, provided.row_type)?;
                }
                for (&id, expected) in &expected.verbs {
                    let provided = provided.verbs.get(&id).ok_or(UnknownVerb(id))?;
                    self.import_type(
                        expected.argument_row_type,
                        remote,
                        provided.argument_row_type,
                    )?;
                    self.import_type(expected.result, remote, provided.result)?;
                }
                require(!expected.allow_skip || provided.allow_skip, QueryRowSetMode)
            }
        }
    }
}

/// The types that a comparison still has to look at. The first type of each
/// pair is what one plan asks for, and the second is what the other one gives.
struct Pairs<'a> {
    /// Applies to the pairs that are added as well.
    references: References<'a>,
    /// Whether the names of record fields count.
    named: bool,
    asked: &'a mut Vec<(TypeId, TypeId)>,
    /// What the plan that asks has to supply itself, such as the event of a verb.
    /// The other plan asks for it, so its type is the first one here.
    supplied: &'a mut Vec<(TypeId, TypeId)>,
}

// Compare two already admitted tables without rebuilding the reader's
// function, relation, and reachability indexes for every member plan.
fn compatible(
    budget: &schema::Budget,
    plan: &ExecutablePlan,
    local: TypeId,
    imported: &ExecutablePlan,
    remote: TypeId,
) -> Check<bool> {
    let mut seen = TypePairs::new();
    let (local, remote) = ((plan, local), (imported, remote));
    compatible_unless(&mut seen, References::Whole, budget, local, remote, true)
}

/// How a comparison treats references.
#[derive(Clone, Copy)]
pub(super) enum References<'a> {
    /// Everything that a reference names is compared.
    Whole,
    /// Compares what a pattern reference asks of whoever gets it. Each use of an
    /// instance checks what it needs of it.
    Patterns,
    /// A stored field holds the reference. One to a stored row fits by the
    /// relation of that row. Each use of an instance or a pattern checks what
    /// it needs of it (XSPACE-37).
    Stored(&'a RowOwners),
    /// Another pattern can supply the types that a stored reference names, so
    /// a row there is compared. Instances and patterns are checked at each use.
    Supplied,
}

/// Compares two types, apart from the pairs in `accepted`. It adds the pairs
/// it compares in the original direction to `accepted`, even on failure. It
/// remembers reversed pairs for this call alone. The names of record fields
/// count only if `named` is set.
pub(super) fn compatible_unless(
    accepted: &mut TypePairs,
    references: References<'_>,
    budget: &schema::Budget,
    (plan, local): (&ExecutablePlan, TypeId),
    (imported, remote): (&ExecutablePlan, TypeId),
    named: bool,
) -> Check<bool> {
    let mut turned = TypePairs::new();
    let (mut asked, mut supplied) = (vec![(local, remote)], Vec::new());
    loop {
        if let Some(pair) = asked.pop() {
            budget.charge(1)?;
            let pairs = Pairs {
                references,
                named,
                asked: &mut asked,
                supplied: &mut supplied,
            };
            if accepted.insert(pair, true).is_none() && !fits(budget, plan, imported, pair, pairs)?
            {
                return Ok(false);
            }
        } else if let Some(pair) = supplied.pop() {
            budget.charge(1)?;
            let pairs = Pairs {
                references,
                named,
                asked: &mut supplied,
                supplied: &mut asked,
            };
            if turned.insert(pair, true).is_none() && !fits(budget, imported, plan, pair, pairs)? {
                return Ok(false);
            }
        } else {
            return Ok(true);
        }
    }
}

/// Compares two types, apart from the types in them, which it adds to `pairs`.
fn fits(
    budget: &schema::Budget,
    plan: &ExecutablePlan,
    imported: &ExecutablePlan,
    (local, remote): (TypeId, TypeId),
    mut pairs: Pairs<'_>,
) -> Check<bool> {
    // The key of a record field is its position in one plan, so two plans
    // can give one key to different fields (XSPACE-38). A tuple has no
    // names, and a plan can state none at all.
    let (ours, theirs) = (
        &plan.interface.record_names,
        &imported.interface.record_names,
    );
    if pairs.named && !ours.is_empty() && !theirs.is_empty() {
        let (ours, theirs) = (ours.get(&local), theirs.get(&remote));
        budget.charge(ours.map_or(0, |names| names.len()))?;
        if ours != theirs {
            return Ok(false);
        }
    }
    let local = plan.types.get(local.0 as usize).ok_or(UnknownType(local))?;
    let remote = imported
        .types
        .get(remote.0 as usize)
        .ok_or(UnknownType(remote))?;
    shape(budget, plan, local, imported, remote, &mut pairs)
}

fn shape(
    budget: &schema::Budget,
    plan: &ExecutablePlan,
    local: &TypeDef,
    imported: &ExecutablePlan,
    remote: &TypeDef,
    pairs: &mut Pairs<'_>,
) -> Check<bool> {
    match (local, remote) {
        (TypeDef::Array { element: l }, TypeDef::Array { element: r })
        | (TypeDef::Set { element: l }, TypeDef::Set { element: r })
        | (TypeDef::Optional { value: l }, TypeDef::Optional { value: r })
        | (TypeDef::Available { value: l }, TypeDef::Available { value: r }) => {
            pairs.asked.push((*l, *r))
        }
        (TypeDef::Map { key: lk, value: lv }, TypeDef::Map { key: rk, value: rv }) => {
            pairs.asked.extend([(*lk, *rk), (*lv, *rv)])
        }
        (
            TypeDef::Signature {
                parameters: l,
                result: lr,
            },
            TypeDef::Signature {
                parameters: r,
                result: rr,
            },
        ) => {
            if l.len() != r.len() {
                return Ok(false);
            }
            pairs
                .supplied
                .extend(r.iter().copied().zip(l.iter().copied()));
            pairs.asked.push((*lr, *rr));
        }
        (TypeDef::Union { cases: l }, TypeDef::Union { cases: r }) => {
            if !l.keys().eq(r.keys()) {
                return Ok(false);
            }
            pairs
                .asked
                .extend(l.values().copied().zip(r.values().copied()));
        }
        (TypeDef::Record { fields: l }, TypeDef::Record { fields: r }) => {
            return Ok(fields(l, r, pairs, |_, field| field.clone()));
        }
        (TypeDef::Row { fields: l }, TypeDef::Row { fields: r }) => {
            // The rows can have either form (LANG-96).
            let held = |ours: bool, field: &FieldType| {
                field.held(if ours { &plan.types } else { &imported.types })
            };
            return Ok(fields(l, r, pairs, held));
        }
        (
            TypeDef::Reference {
                kind: RefKind::Instance { .. },
            },
            TypeDef::Reference {
                kind: RefKind::Instance { .. },
            },
        ) if !matches!(pairs.references, References::Whole) => {}
        (
            TypeDef::Reference {
                kind: RefKind::PatternRef { .. },
            },
            TypeDef::Reference {
                kind: RefKind::PatternRef { .. },
            },
        ) if matches!(
            pairs.references,
            References::Stored(_) | References::Supplied
        ) => {}
        (TypeDef::Reference { kind: l }, TypeDef::Reference { kind: r }) => {
            return match pairs.references {
                References::Stored(owners) => {
                    stored_reference(owners, budget, plan, l, imported, r, pairs)
                }
                _ => reference(budget, plan, l, imported, r, pairs),
            };
        }
        // Effect-vector provenance is local to the sink that produced it.
        (
            TypeDef::Vector {
                source: VectorSource::Effect { .. },
            },
            _,
        ) => return Ok(false),
        _ => return Ok(local == remote),
    }
    Ok(true)
}

/// Compares fields in the form that `form` gives them. It is told whether a field
/// is a local one.
fn fields<K: Ord>(
    local: &PlanTable<K, FieldType>,
    remote: &PlanTable<K, FieldType>,
    pairs: &mut Pairs<'_>,
    form: impl Fn(bool, &FieldType) -> FieldType,
) -> bool {
    if !local.keys().eq(remote.keys()) {
        return false;
    }
    for (l, r) in local.values().zip(remote.values()) {
        let (l, r) = (form(true, l), form(false, r));
        if l.optional != r.optional {
            return false;
        }
        pairs.asked.push((l.ty, r.ty));
    }
    true
}

/// Compares two references that a stored field can hold.
///
/// A reference designates a row (DATA-10) and holds nothing of it, so it stays
/// good while it names rows of the same relations. What may change in those
/// rows is decided where their relation is compared.
fn stored_reference(
    owners: &RowOwners,
    budget: &schema::Budget,
    plan: &ExecutablePlan,
    local: &RefKind,
    imported: &ExecutablePlan,
    remote: &RefKind,
    pairs: &mut Pairs<'_>,
) -> Check<bool> {
    if let (RefKind::RowRef { row_type: l }, RefKind::RowRef { row_type: r }) = (local, remote)
        && let Some(same) = owners.same(*l, *r)
    {
        return Ok(same);
    }
    // It names its owner by a reference to that row.
    if let RefKind::PerRowRef { .. } = local {
        return reference(budget, plan, local, imported, remote, pairs);
    }
    // Another pattern can supply what any other reference names, and its types
    // are not compared in this upgrade. So they have to be as before.
    let (mut asked, mut supplied) = (Vec::new(), Vec::new());
    let mut named = Pairs {
        references: References::Supplied,
        named: pairs.named,
        asked: &mut asked,
        supplied: &mut supplied,
    };
    if !reference(budget, plan, local, imported, remote, &mut named)? {
        return Ok(false);
    }
    for (ours, theirs, pairs) in [(plan, imported, asked), (imported, plan, supplied)] {
        let mut seen = TypePairs::new();
        for (l, r) in pairs {
            let (l, r) = ((ours, l), (theirs, r));
            if !compatible_unless(&mut seen, References::Supplied, budget, l, r, true)? {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

fn reference(
    budget: &schema::Budget,
    plan: &ExecutablePlan,
    local: &RefKind,
    imported: &ExecutablePlan,
    remote: &RefKind,
    pairs: &mut Pairs<'_>,
) -> Check<bool> {
    match (local, remote) {
        (RefKind::RowRef { row_type: l }, RefKind::RowRef { row_type: r })
        | (RefKind::Collection { row_type: l }, RefKind::Collection { row_type: r })
        | (RefKind::Output { row_type: l }, RefKind::Output { row_type: r })
        | (RefKind::Query { signature: l }, RefKind::Query { signature: r })
        | (RefKind::Verb { signature: l }, RefKind::Verb { signature: r }) => {
            pairs.asked.push((*l, *r))
        }
        (
            RefKind::FieldRef {
                row_type: l,
                field: lf,
            },
            RefKind::FieldRef {
                row_type: r,
                field: rf,
            },
        )
        | (
            RefKind::Writable {
                row_type: l,
                field: lf,
            },
            RefKind::Writable {
                row_type: r,
                field: rf,
            },
        ) if lf == rf => pairs.asked.push((*l, *r)),
        (
            RefKind::PerRowRef {
                interface: li,
                owner: l,
            },
            RefKind::PerRowRef {
                interface: ri,
                owner: r,
            },
        ) if li == ri => pairs.asked.push((*l, *r)),
        (RefKind::Instance { interface: li }, RefKind::Instance { interface: ri }) => {
            return compatible_interface(budget, plan, *li, imported, *ri, pairs);
        }
        (RefKind::PatternRef { interface: li }, RefKind::PatternRef { interface: ri }) => {
            return Ok(
                compatible_interface(budget, plan, *li, imported, *ri, pairs)?
                    && names_inputs(budget, plan, *li, imported, *ri)?,
            );
        }
        _ => return Ok(local == remote),
    }
    Ok(true)
}

/// Whoever gets a pattern reference supplies the inputs that are left. So its
/// contract has to name each one that the pattern requires (DATA-73, DATA-74).
fn names_inputs(
    budget: &schema::Budget,
    plan: &ExecutablePlan,
    local: InterfaceId,
    imported: &ExecutablePlan,
    remote: InterfaceId,
) -> Check<bool> {
    let (Ok(expected), Ok(supplied)) = (contract(plan, local), contract(imported, remote)) else {
        return Ok(local == remote);
    };
    let work = field_work(&supplied.inputs).saturating_mul(1 + expected.inputs.len());
    budget.charge(1 + scan_work(work))?;
    Ok(supplied.inputs.values().all(|have| {
        let mut named = expected.inputs.values();
        have.ty.optional
            || matches!(
                imported.types.get(have.ty.ty.0 as usize),
                Some(TypeDef::Optional { .. })
            )
            || named.any(|want| have.name.accepts(&want.name))
    }))
}

/// Checks the contract of an instance or pattern reference across independently
/// interned plans.
fn compatible_interface(
    budget: &schema::Budget,
    plan: &ExecutablePlan,
    local: InterfaceId,
    imported: &ExecutablePlan,
    remote: InterfaceId,
    pairs: &mut Pairs<'_>,
) -> Check<bool> {
    let (Ok(expected), Ok(supplied)) = (contract(plan, local), contract(imported, remote)) else {
        return Ok(local == remote);
    };
    // An expected export can be compared with every supplied one of its kind.
    let mut work = 0;
    for (names, candidates) in [
        (field_work(&expected.inputs), supplied.inputs.len()),
        // The text contracts compare the outputs again.
        (field_work(&expected.outputs), 2 * supplied.outputs.len()),
        (query_work(expected), supplied.queries.len()),
        (verb_work(expected), supplied.verbs.len()),
    ] {
        work = names.saturating_mul(1 + candidates).saturating_add(work);
    }
    budget.charge(1 + scan_work(work))?;
    if expected.allow_skip && !supplied.allow_skip {
        return Ok(false);
    }
    let text_ok = plan
        .interface
        .text_contracts
        .get(&local)
        .is_none_or(|fields| {
            fields.iter().all(|(field, write)| {
                expected.outputs.get(field).is_some_and(|want| {
                    supplied.outputs.iter().any(|(id, have)| {
                        have.name.accepts(&want.name)
                            && imported
                                .interface
                                .text_contracts
                                .get(&remote)
                                .and_then(|map| map.get(id))
                                .is_some_and(|actual| !*write || *actual)
                    })
                })
            })
        });
    if !text_ok {
        return Ok(false);
    }
    for (ours, theirs, supplied_by_us) in [
        (&expected.inputs, &supplied.inputs, true),
        (&expected.outputs, &supplied.outputs, false),
    ] {
        for want in ours.values() {
            let Some(have) = theirs.values().find(|have| {
                have.name.accepts(&want.name)
                    && want.ty.optional == have.ty.optional
                    && match (want.ty.requires_integrity, have.ty.requires_integrity) {
                        (None, None) => true,
                        (Some(w), Some(h)) => plan.policies.get(&w) == imported.policies.get(&h),
                        _ => false,
                    }
            }) else {
                return Ok(false);
            };
            if supplied_by_us {
                pairs.supplied.push((have.ty.ty, want.ty.ty));
            } else {
                pairs.asked.push((want.ty.ty, have.ty.ty));
            }
        }
    }
    for want in expected.queries.values() {
        let Some(have) = supplied.queries.values().find(|have| {
            have.name.accepts(&want.name)
                && want.parameters.len() == have.parameters.len()
                && want
                    .parameters
                    .iter()
                    .zip(&have.parameters)
                    .all(|(l, r)| l.id == r.id && l.source == r.source)
        }) else {
            return Ok(false);
        };
        let parameters = want.parameters.iter().zip(&have.parameters);
        pairs.supplied.extend(parameters.map(|(l, r)| (r.ty, l.ty)));
        pairs.asked.push((want.row_type, have.row_type));
    }
    for want in expected.verbs.values() {
        let Some(have) = supplied.verbs.values().find(|have| {
            have.name.accepts(&want.name)
                && want.caller_requirements.is_none_or(|id| {
                    have.caller_requirements
                        .is_some_and(|rid| imported.policies.get(&rid) == plan.policies.get(&id))
                })
        }) else {
            return Ok(false);
        };
        pairs
            .supplied
            .push((have.argument_row_type, want.argument_row_type));
        pairs.asked.push((want.result, have.result));
    }
    Ok(true)
}

/// Counts the units for comparing an interface with another one. That reads
/// each entry and the text of its names.
pub(super) fn interface_work(contract: &MinimumInterface) -> usize {
    field_work(&contract.inputs)
        + field_work(&contract.outputs)
        + query_work(contract)
        + verb_work(contract)
}

fn field_work(fields: &PlanTable<ExportFieldId, ContractField>) -> usize {
    fields.values().map(|field| name_work(&field.name)).sum()
}

fn query_work(contract: &MinimumInterface) -> usize {
    let work = |query: &ContractQuery| query.parameters.len() + name_work(&query.name);
    contract.queries.values().map(work).sum()
}

fn verb_work(contract: &MinimumInterface) -> usize {
    contract
        .verbs
        .values()
        .map(|verb| name_work(&verb.name))
        .sum()
}

/// Counts the units for comparing an export name and its former names.
pub(super) fn name_work(name: &ExportName) -> usize {
    let text = |text: &Text| 1 + scan_work(text.index_key().len());
    name.former.iter().map(text).sum::<usize>() + text(&name.current)
}

/// Resolves a unique export across independent plan identifier spaces.
fn named<T>(mut matches: impl Iterator<Item = T>) -> Check<Option<T>> {
    let first = matches.next();
    require(matches.next().is_none(), InvalidBinding)?;
    Ok(first)
}

impl PlanSchema<'_> {
    /// Resolves DATA-88 to a verified provider input. The reader's minimum
    /// controls whether a writable provider can be used for editing.
    pub fn member_text(
        &self,
        interface: InterfaceId,
        field: ExportFieldId,
        provider: &PlanSchema<'_>,
        write: bool,
    ) -> Admission<InputId> {
        let budget = schema::Budget::default();
        let check = || -> Check<_> {
            let expected = contract(self.plan, interface)?
                .outputs
                .get(&field)
                .ok_or(InvalidBinding)?;
            let permission = self
                .interface
                .text_contracts
                .get(&interface)
                .and_then(|fields| fields.get(&field))
                .ok_or(InvalidBinding)?;
            require(!write || *permission, InvalidBinding)?;
            require(
                text_contract_fits(self.plan, provider.plan, interface),
                InvalidBinding,
            )?;
            let declared = provider
                .interface
                .provides
                .get(&interface)
                .and_then(|contract| contract.outputs.get(&field))
                .ok_or(InvalidBinding)?;
            require(declared.name.accepts(&expected.name), InvalidBinding)?;
            let (&view, _) = named(
                provider
                    .interface
                    .outputs
                    .iter()
                    .filter(|(_, out)| out.name.accepts(&declared.name)),
            )?
            .ok_or(InvalidBinding)?;
            provider
                .interface
                .text_exports
                .get(&view)
                .copied()
                .ok_or(InvalidBinding)
        };
        check().map_err(|failure| budget.rejection(failure))
    }

    /// Resolve a selected scalar by export name, never by the provider's local ID.
    pub fn slot_output(
        &self,
        site: SubPlanUseId,
        provider: &PlanSchema<'_>,
    ) -> Option<(ViewId, FieldId)> {
        let field = self.interface.ref_outputs.get(&site)?;
        let SubPlanTarget::Reference { interface } = self.sub_plans.get(&site)?.target else {
            return None;
        };
        let required = self
            .interface
            .requires
            .get(&interface)?
            .outputs
            .get(field)?;
        let mut candidates = provider
            .interface
            .outputs
            .iter()
            .filter(|(_, o)| o.name.accepts(&required.name));
        let (&view, output) = candidates.next()?;
        if candidates.next().is_some() {
            return None;
        }
        let column = output.fields.values().find(|v| {
            v.name.accepts(&required.name) && self.accepts_export(required.ty.ty, provider, v.ty.ty)
        })?;
        Some((view, column.field))
    }

    /// A late-bound slot requires its named scalar exports even when the
    /// two plans assigned different local IDs to those fields.
    pub fn accepts_slot(&self, interface: InterfaceId, provider: &PlanSchema<'_>) -> bool {
        let Some(contract) = self.interface.requires.get(&interface) else {
            return false;
        };
        self.accepts_minimum(contract, provider)
    }

    /// A member mount may rely on the verified minimum of the wrapper's
    /// instance input. A local declaration still has to satisfy the slot.
    pub fn accepts_mount(&self, interface: InterfaceId, provider: &PlanSchema<'_>) -> bool {
        let contract = self.interface.requires.get(&interface);
        contract.is_some_and(|contract| self.accepts_inherited(contract, provider))
    }

    /// Checks a part of a slot against what a wrapper declares and the minimum of
    /// the instance input whose members it passes on.
    pub fn accepts_inherited(
        &self,
        contract: &MinimumInterface,
        provider: &PlanSchema<'_>,
    ) -> bool {
        let Some(input) = provider.interface.delegate else {
            return self.accepts_minimum(contract, provider);
        };
        let TypeDef::Reference {
            kind: RefKind::Instance {
                interface: inherited,
            },
        } = provider.types[provider.inputs[&input].ty.0 as usize]
        else {
            return false;
        };
        let minimum = &provider.interface.requires[&inherited];
        self.slot_members(contract, provider, Some(minimum))
    }

    /// Check the portion of a slot supplied by a single declaring plan.
    pub fn accepts_minimum(&self, contract: &MinimumInterface, provider: &PlanSchema<'_>) -> bool {
        self.slot_members(contract, provider, None)
    }

    /// Whether the provider gives a field of an interface, or this plan can do
    /// without it.
    pub fn gives_field(&self, field: &ContractField, provider: &PlanSchema<'_>) -> bool {
        field.ty.optional
            || matches!(self.types[field.ty.ty.0 as usize], TypeDef::Optional { .. })
            || self.field_result(field, provider).is_some()
            || self.copies_field(field, provider)
    }

    fn slot_members(
        &self,
        contract: &MinimumInterface,
        provider: &PlanSchema<'_>,
        inherited: Option<&MinimumInterface>,
    ) -> bool {
        let forwarded =
            |name: &ExportName| inherited.filter(|_| !provider.interface.declares_member(name));
        contract.outputs.values().all(|f| {
            self.gives_field(f, provider)
                || forwarded(&f.name).is_some_and(|m| {
                    m.outputs.values().any(|p| {
                        p.name.accepts(&f.name)
                            && !p.ty.optional
                            && self.forwarded_field(f, provider, p)
                    })
                })
        }) && contract.queries.values().all(|query| {
            // Row contracts belong to template mounts and durable queries.
            // Only a value-returning method calls an output on the provider.
            matches!(self.types[query.row_type.0 as usize], TypeDef::Row { .. })
                || forwarded(&query.name).is_some_and(|m| {
                    m.queries
                        .values()
                        .any(|q| self.inherits_query(query, provider, q))
                })
                || self.member_query(query, provider).is_some()
        }) && contract.verbs.values().all(|v| {
            forwarded(&v.name).is_some_and(|m| m.verbs.values().any(|p| p.name.accepts(&v.name)))
                || provider
                    .interface
                    .verbs
                    .values()
                    .any(|p| p.name.accepts(&v.name))
        })
    }

    /// Resolves a member mount, preferring the provider's web presentation.
    /// A provider without a view uses the reader's minimum (CLIENT-41).
    pub fn member_view(
        &self,
        interface: InterfaceId,
        view: ViewId,
        provider: &PlanSchema<'_>,
    ) -> Admission<Option<ViewId>> {
        let budget = schema::Budget::default();
        let check = || -> Check<_> {
            require(
                text_contract_fits(self.plan, provider.plan, interface),
                InvalidBinding,
            )?;
            let expected = contract(self.plan, interface)?
                .queries
                .get(&ExportQueryId(view.0))
                .ok_or(UnknownView(view))?;
            let contract = provider
                .interface
                .provides
                .get(&interface)
                .ok_or(UnknownInterface(interface))?;
            let Some(query) = named(
                contract
                    .queries
                    .values()
                    .filter(|q| q.name.accepts(&expected.name)),
            )?
            else {
                return Ok(None);
            };
            let id = if expected.name.current.index_key() == b"[UI]"
                && provider.interface.web_presentation().is_some()
            {
                let member = ViewId(interface.0);
                require(
                    provider.web_member_template(member).is_some(),
                    InvalidBinding,
                )?;
                member
            } else {
                let Some((&id, output)) = named(
                    provider
                        .interface
                        .outputs
                        .iter()
                        .filter(|(_, o)| o.name.accepts(&query.name)),
                )?
                else {
                    return Ok(None);
                };
                require(query.row_type == output.row_type, InvalidBinding)?;
                id
            };
            let selected = provider.views.get(&id).ok_or(UnknownView(id))?;
            require(
                selected.row_type == query.row_type
                    && query.parameters.is_empty()
                    && expected.parameters.is_empty(),
                InvalidBinding,
            )?;
            require(
                compatible(
                    &budget,
                    self.plan,
                    expected.row_type,
                    provider,
                    query.row_type,
                )?,
                InvalidBinding,
            )?;
            Ok(selected.template.map(|_| id))
        };
        check().map_err(|failure| budget.rejection(failure))
    }

    /// Resolves a reader's declared verb to the provider's exported handler.
    /// Provider caller requirements remain attached to the handler.
    pub fn member_verb(
        &self,
        interface: InterfaceId,
        verb: VerbId,
        provider: &PlanSchema<'_>,
    ) -> Admission<HandlerId> {
        let budget = schema::Budget::default();
        let check = || -> Check<_> {
            let expected = contract(self.plan, interface)?
                .verbs
                .get(&verb)
                .ok_or(UnknownVerb(verb))?;
            let contract = provider
                .interface
                .provides
                .get(&interface)
                .ok_or(UnknownInterface(interface))?;
            let declared = named(
                contract
                    .verbs
                    .values()
                    .filter(|v| v.name.accepts(&expected.name)),
            )?
            .ok_or(UnknownVerb(verb))?;
            let (&exported, export) = named(
                provider
                    .interface
                    .verbs
                    .iter()
                    .filter(|(_, v)| v.name.accepts(&declared.name)),
            )?
            .ok_or(UnknownVerb(verb))?;
            require(
                export.argument_row_type == declared.argument_row_type
                    && export.result == declared.result
                    && declared
                        .caller_requirements
                        .is_none_or(|id| export.caller_requirements == Some(id)),
                InvalidBinding,
            )?;
            if let Some(required) = expected.caller_requirements {
                require(
                    export
                        .caller_requirements
                        .is_some_and(|id| provider.policies[&id] == self.policies[&required]),
                    InvalidPolicy,
                )?;
            }
            let sent = Arguments::required(self, interface, verb).ok_or(UnknownVerb(verb))?;
            let received = Arguments::exported(provider, exported).ok_or(UnknownVerb(exported))?;
            require(
                accepts_arguments(self, sent, provider, received)
                    && compatible(&budget, self.plan, expected.result, provider, export.result)?,
                InvalidBinding,
            )?;
            Ok(export.handler)
        };
        check().map_err(|failure| budget.rejection(failure))
    }

    /// Checks the shape of a named root export across independently interned plans.
    pub fn accepts_export(&self, local: TypeId, provider: &PlanSchema<'_>, remote: TypeId) -> bool {
        compatible(
            &schema::Budget::default(),
            self.plan,
            local,
            provider.plan,
            remote,
        )
        .unwrap_or(false)
    }

    /// Checks a single field offered to a wish (DATA-93). A wished instance
    /// travels as a handle. Its members are checked against the instance at
    /// each use (DATA-95, XSPACE-37), just as for a verb argument.
    pub fn accepts_wished_export(
        &self,
        local: TypeId,
        provider: &PlanSchema<'_>,
        remote: TypeId,
    ) -> bool {
        let kind = |id: TypeId| self.types.get(id.0 as usize);
        let requested = match kind(local) {
            Some(TypeDef::Optional { value }) => kind(*value),
            ty => ty,
        };
        match requested {
            Some(TypeDef::Reference {
                kind: RefKind::Instance { .. },
            }) => self.accepts_argument(local, provider, remote),
            _ => self.accepts_export(local, provider, remote),
        }
    }

    /// Checks that a verb which takes the type `local` can take an argument of the
    /// type `remote` from `sender`. The sender and receiver can name different
    /// interfaces for an instance. Each use checks the members it needs against
    /// the instance itself (XSPACE-37).
    pub fn accepts_argument(&self, local: TypeId, sender: &PlanSchema<'_>, remote: TypeId) -> bool {
        compatible_unless(
            &mut TypePairs::new(),
            References::Patterns,
            &schema::Budget::default(),
            (self.plan, local),
            (sender.plan, remote),
            true,
        )
        .unwrap_or(false)
    }

    /// Checks that a stored value of the type `local` is one of the type `remote`
    /// of the next version. The contract of an instance or a pattern that the value
    /// refers to can be another one. A row that it refers to is compared.
    pub fn keeps_stored(&self, local: TypeId, next: &PlanSchema<'_>, remote: TypeId) -> bool {
        compatible_unless(
            &mut TypePairs::new(),
            References::Supplied,
            &schema::Budget::default(),
            (self.plan, local),
            (next.plan, remote),
            true,
        )
        .unwrap_or(false)
    }
}

/// The relations that each row type of two versions of one pattern belongs to.
///
/// A relation keeps its number through a change of its name or its fields
/// (LIFE-2). Only relations without fields can share a row type.
pub(super) struct RowOwners {
    old: BTreeMap<TypeId, Vec<RelationId>>,
    new: BTreeMap<TypeId, Vec<RelationId>>,
}

impl RowOwners {
    /// Reports whether both row types belong to the same relations. There is
    /// no answer if neither belongs to one. The store compares a column of
    /// references in the same way.
    fn same(&self, before: TypeId, after: TypeId) -> Option<bool> {
        match (self.old.get(&before), self.new.get(&after)) {
            (None, None) => None,
            (before, after) => Some(before == after),
        }
    }
}

/// Compares the types of stored fields between two versions of one pattern.
pub(crate) struct StoredTypes<'a> {
    old: &'a PlanSchema<'a>,
    new: &'a PlanSchema<'a>,
    owners: RowOwners,
}

impl<'a> StoredTypes<'a> {
    pub fn new(old: &'a PlanSchema<'a>, new: &'a PlanSchema<'a>) -> Self {
        let owners = |schema: &PlanSchema<'_>| {
            let mut owners = BTreeMap::<TypeId, Vec<RelationId>>::new();
            for (id, relation) in &schema.plan.relations {
                owners.entry(relation.row_type).or_default().push(*id);
            }
            owners
        };
        let owners = RowOwners {
            old: owners(old),
            new: owners(new),
        };
        Self { old, new, owners }
    }

    /// Checks that a value stored in a field of type `before` can be read as `after`.
    /// The contract of an instance or a pattern that the value refers to can be
    /// another one.
    pub fn accepts(&self, before: TypeId, after: TypeId) -> bool {
        compatible_unless(
            &mut TypePairs::new(),
            References::Stored(&self.owners),
            &schema::Budget::default(),
            (self.old.plan, before),
            (self.new.plan, after),
            true,
        )
        .unwrap_or(false)
    }
}

/// DATA-88. A projected string alone cannot supply a text binding.
fn text_contract_fits(reader: &ExecutablePlan, provider: &ExecutablePlan, id: InterfaceId) -> bool {
    reader
        .interface
        .text_contracts
        .get(&id)
        .is_none_or(|expected| {
            provider
                .interface
                .text_contracts
                .get(&id)
                .is_some_and(|actual| {
                    expected.iter().all(|(field, write)| {
                        actual.get(field).is_some_and(|have| !*write || *have)
                    })
                })
        })
}
