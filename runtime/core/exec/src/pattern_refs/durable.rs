//! Checks bindings and site interfaces against installed executables.

use std::collections::BTreeMap;

use commonfabric_core_ir::{identity::Id, partition::Partition, plan::*};
use commonfabric_core_kernel::{Clearance, LabelDictionary, TimedLabel};
use commonfabric_core_store::{
    binding::{Error, Result, Snapshot, Store, Writer},
    instances::{Instance, Labeled, PatternReference, Source},
    schema::key::Kind,
};

use crate::{
    InstalledPlan, VerifiedPlan,
    instances::{Contract, Creation, Field, FieldMap, Pattern, Shape, State},
    members::Plans,
};

fn invalid() -> Error {
    Error::Format("Incompatible pattern reference")
}

fn kind(plan: &ExecutablePlan, ty: TypeId) -> Result<Kind> {
    Ok(match plan.types.get(ty.0 as usize).ok_or_else(invalid)? {
        TypeDef::Optional { value } => return kind(plan, *value),
        TypeDef::Unit | TypeDef::Null => Kind::Unit,
        TypeDef::Bool => Kind::Bool,
        TypeDef::Number => Kind::Number,
        TypeDef::Int | TypeDef::Date | TypeDef::Time => Kind::Int,
        TypeDef::Decimal { scale } => Kind::Decimal(*scale),
        TypeDef::String => Kind::Text,
        TypeDef::Principal | TypeDef::Opaque => Kind::Opaque,
        TypeDef::Bytes => Kind::Bytes,
        TypeDef::Reference { .. } => Kind::Ref,
        TypeDef::Enum { .. } | TypeDef::UnavailableReason => Kind::Enum,
        TypeDef::Array { .. }
        | TypeDef::Record { .. }
        | TypeDef::Row { .. }
        | TypeDef::Union { .. }
        | TypeDef::Vector { .. }
        | TypeDef::Blob => Kind::Compound,
        _ => return Err(invalid()),
    })
}

pub(crate) fn output_shape(plan: &ExecutablePlan, view: ViewId) -> Result<Shape> {
    let output = plan.interface.outputs.get(&view).ok_or_else(invalid)?;
    let declaration = &plan.views[&view];
    let mut shape = Shape {
        allow_skip: declaration.inputs.iter().all(|input| match input {
            ViewInput::Relation { relation } => plan.relations[relation].allow_skip,
            ViewInput::ThroughField { target, .. }
            | ViewInput::BindingRelation {
                relation: target, ..
            } => plan.relations.get(target).is_some_and(|d| d.allow_skip),
            ViewInput::Members { interface, .. } => plan
                .interface
                .requires
                .get(interface)
                .is_some_and(|i| i.allow_skip),
            _ => true,
        }),
        ..Shape::default()
    };
    for field in output.fields.values() {
        shape.fields.insert(
            field.field,
            Field {
                kind: kind(plan, field.ty.ty)?,
                optional: field.ty.optional,
                name: Some(field.name.clone()),
            },
        );
    }
    Ok(shape)
}

fn contracts(plan: &ExecutablePlan) -> Result<BTreeMap<InputId, Contract>> {
    let mut contracts = BTreeMap::new();
    for (&id, input) in &plan.inputs {
        let contract = match &input.kind {
            InputKind::Value => Contract::Value(kind(plan, input.ty)?),
            InputKind::Reference { reads, writes } => {
                let TypeDef::Reference {
                    kind:
                        RefKind::RowRef { row_type }
                        | RefKind::FieldRef { row_type, .. }
                        | RefKind::Writable { row_type, .. },
                } = &plan.types[input.ty.0 as usize]
                else {
                    return Err(invalid());
                };
                let TypeDef::Row { fields } = &plan.types[row_type.0 as usize] else {
                    return Err(invalid());
                };
                let mut shape = Shape::default();
                for &id in reads.union(writes) {
                    let field = fields.get(&id).ok_or_else(invalid)?;
                    shape.fields.insert(
                        id,
                        Field {
                            kind: kind(plan, field.ty)?,
                            optional: field.optional,
                            name: None,
                        },
                    );
                }
                Contract::Reference(shape)
            }
            InputKind::Query { parameters } => {
                let mut shape = Shape::default();
                for parameter in parameters {
                    shape
                        .parameters
                        .insert(parameter.id, kind(plan, parameter.ty)?);
                }
                Contract::Query(shape)
            }
        };
        contracts.insert(id, contract);
    }
    Ok(contracts)
}

/// Starts an unbound pattern from the verifier's input declaration.
pub fn pattern(home: Id, verified: &VerifiedPlan<'_>) -> Result<Pattern> {
    let plan = verified.executable();
    Ok(Pattern::new(
        home,
        verified.hash(),
        plan.header.lineage,
        contracts(plan)?,
    ))
}

fn restore(
    reference: &PatternReference,
    verified: &VerifiedPlan<'_>,
    mut exports: impl FnMut(&Source) -> Result<Shape>,
) -> Result<Pattern> {
    if reference.lineage != verified.executable().header.lineage.0 {
        return Err(invalid());
    }
    let mut p = pattern(Id::from_bytes(reference.home), verified)?;
    for (&id, binding) in &reference.inputs {
        bind(
            &mut p,
            verified,
            InputId(id),
            binding.source.clone(),
            &exports(&binding.source)?,
        )?;
    }
    Ok(p)
}

fn bind(
    pattern: &mut Pattern,
    verified: &VerifiedPlan<'_>,
    id: InputId,
    source: Source,
    exports: &Shape,
) -> Result<()> {
    let input = verified.executable().inputs.get(&id).ok_or_else(invalid)?;
    if let (InputKind::Reference { writes, .. }, Source::Reference(link)) = (&input.kind, &source)
        && !writes.is_empty()
        && !link.writable
    {
        return Err(invalid());
    }
    let mut ty = input.ty;
    while let TypeDef::Optional { value } = verified.types[ty.0 as usize] {
        ty = value;
    }
    if let (
        TypeDef::Enum { cases },
        Source::Value(Labeled {
            value: commonfabric_core_store::schema::Value::Enum(v),
            ..
        }),
    ) = (&verified.types[ty.0 as usize], &source)
        && !cases.contains_key(v)
    {
        return Err(invalid());
    }
    pattern.bind(id, source, exports).map_err(|_| invalid())
}

/// Creates a local reference only for a verified, installed executable.
/// Transporting the resulting portable value uses the store's interner.
pub fn store(
    writer: &Writer<'_>,
    verified: &VerifiedPlan<'_>,
    reference: &PatternReference,
    exports: impl FnMut(&Source) -> Result<Shape>,
) -> Result<i64> {
    if reference.hash != verified.hash().0 || !writer.has_plan(verified.hash())? {
        return Err(invalid());
    }
    let checked = restore(reference, verified, exports)?;
    writer.register_pattern(reference)?;
    writer.intern_pattern(&checked.reference())
}

/// Fetches only on a local miss. Verification precedes schema installation.
pub fn resolve(
    store: &mut Store,
    reference: &PatternReference,
    fetch: impl FnOnce(Id, PlanHash) -> Result<Vec<u8>>,
) -> Result<InstalledPlan> {
    let (hash, local) = store.reader()?.read(|s| {
        let hash = s.current_pattern(reference)?;
        Ok((hash, s.plan_bytes(hash)?))
    })?;
    let missing = local.is_none();
    let bytes = match local {
        Some(bytes) => bytes,
        None => fetch(Id::from_bytes(reference.home), hash)?,
    };
    let installed = InstalledPlan::install(&bytes, hash).map_err(|_| invalid())?;
    let verified = installed.verified();
    if verified.executable().header.lineage.0 != reference.lineage {
        return Err(invalid());
    }
    if missing {
        store.install_plan(verified.executable())?;
    }
    if hash.0 == reference.hash {
        store.write(|w| w.register_pattern(reference))?;
    }
    Ok(installed)
}

/// Selects a verified successor once the space has installed its schema.
/// Stored bindings must still denote the same inputs under the successor.
pub fn upgrade(
    writer: &Writer<'_>,
    previous: &commonfabric_core_verify::PlanSchema<'_>,
    next: &VerifiedPlan<'_>,
) -> Result<()> {
    let old = previous.executable();
    let new = next.executable();
    if old.header.lineage != new.header.lineage {
        return Err(invalid());
    }
    let before = contracts(old)?;
    let after = contracts(new)?;
    for id in writer.bound_inputs(old.header.lineage)? {
        let a = old.inputs.get(&id).ok_or_else(invalid)?;
        let b = new.inputs.get(&id).ok_or_else(invalid)?;
        if a.kind != b.kind
            || before[&id] != after[&id]
            || old.types[a.ty.0 as usize] != new.types[b.ty.0 as usize]
        {
            return Err(invalid());
        }
    }
    writer.advance_pattern(old.header.lineage, Some(previous.hash()), next.hash())
}

/// Session facts, acting integrity and destination policy resolved by the host.
pub struct Access<'a> {
    pub labels: &'a mut LabelDictionary,
    pub classes: &'a BTreeMap<u32, TimedLabel>,
    pub viewer: &'a Clearance,
    pub requirements: &'a BTreeMap<PolicyId, Clearance>,
    pub actor: &'a TimedLabel,
    pub floor: &'a Clearance,
    pub destination: u32,
}

impl Access<'_> {
    pub(crate) fn read(&mut self, id: u32) -> Result<&TimedLabel> {
        let label = self.classes.get(&id).ok_or_else(invalid)?;
        if self.labels.can_access_id(self.viewer, label) != Ok(true) {
            return Err(Error::Format("Pattern read refused"));
        }
        Ok(label)
    }

    fn observe(&mut self, reference: &PatternReference, location: u32) -> Result<TimedLabel> {
        let mut label = self.read(location)?.clone();
        for binding in reference.inputs.values() {
            let mut join = |class| {
                let other = self.read(class)?.clone();
                label = self
                    .labels
                    .join_ids(&label, &other)
                    .map_err(|_| invalid())?;
                Ok::<_, Error>(())
            };
            match &binding.source {
                Source::Instance(v) => join(v.label)?,
                Source::Verb(v) => join(v.target.label)?,
                Source::Value(v) => join(v.label)?,
                Source::Reference(link) => {
                    join(link.label)?;
                    join(link.supplier)?;
                }
                Source::Query { parameters, .. } => {
                    for v in parameters.values() {
                        join(v.label)?;
                    }
                }
            }
        }
        Ok(label)
    }

    fn check_inputs(&mut self, plan: &ExecutablePlan, reference: &PatternReference) -> Result<()> {
        for (id, input) in &plan.inputs {
            if let Some(policy) = input.requires_integrity {
                let floor = self.requirements.get(&policy).ok_or_else(invalid)?;
                let class = match &reference.inputs.get(&id.0).ok_or_else(invalid)?.source {
                    Source::Instance(v) => v.label,
                    Source::Verb(v) => v.target.label,
                    Source::Value(v) => v.label,
                    Source::Reference(link) => link.label,
                    Source::Query { .. } => return Err(invalid()),
                };
                let label = self.classes.get(&class).ok_or_else(invalid)?;
                if self.labels.satisfies_integrity_id(floor, label) != Ok(true) {
                    return Err(invalid());
                }
            }
        }
        Ok(())
    }

    pub(crate) fn admit(&mut self, reference: &PatternReference, location: u32) -> Result<()> {
        let source = self.observe(reference, location)?;
        let destination = self.classes.get(&self.destination).ok_or_else(invalid)?;
        if self.labels.satisfies_integrity_id(self.floor, self.actor) != Ok(true)
            || self.labels.can_write_ids(&source, destination) != Ok(true)
        {
            return Err(Error::Format("Pattern creation refused"));
        }
        Ok(())
    }
}

/// A dynamic site's contract contains no plan identity.
pub struct Site {
    id: SiteId,
    supplied: BTreeMap<InputId, Contract>,
    output: Option<(ViewId, Shape)>,
    maps: BTreeMap<PlanHash, FieldMap>,
}

pub struct Application {
    pub slot: i64,
    pub location: u32,
    pub supplied: BTreeMap<InputId, Source>,
}

impl Site {
    pub fn new(
        id: SiteId,
        supplied: BTreeMap<InputId, Contract>,
        output: Option<(ViewId, Shape)>,
    ) -> Self {
        Self {
            id,
            supplied,
            output,
            maps: BTreeMap::new(),
        }
    }

    fn check(&mut self, verified: &VerifiedPlan<'_>) -> Result<&FieldMap> {
        if let std::collections::btree_map::Entry::Vacant(entry) = self.maps.entry(verified.hash())
        {
            let plan = verified.executable();
            let required = contracts(plan)?;
            if self
                .supplied
                .iter()
                .any(|(id, c)| required.get(id) != Some(c))
            {
                return Err(invalid());
            }
            let fields = match &self.output {
                None => FieldMap::new(),
                Some((view, shape)) => shape
                    .bind(&output_shape(plan, *view)?)
                    .map_err(|_| invalid())?,
            };
            entry.insert(fields);
        }
        Ok(&self.maps[&verified.hash()])
    }

    fn prepare(
        &mut self,
        verified: &VerifiedPlan<'_>,
        reference: &PatternReference,
        application: &Application,
        access: &Access<'_>,
        mut exports: impl FnMut(&Source) -> Result<Shape>,
    ) -> Result<Pattern> {
        self.check(verified)?;
        if application.supplied.keys().ne(self.supplied.keys()) {
            return Err(invalid());
        }
        let mut p = restore(reference, verified, &mut exports)?;
        for (&id, source) in &application.supplied {
            bind(&mut p, verified, id, source.clone(), &exports(source)?)?;
        }
        let bound = p.reference();
        let plan = verified.executable();
        for (&id, input) in &plan.inputs {
            if bound.inputs.contains_key(&id.0) {
                continue;
            }
            let default = input.default.ok_or_else(invalid)?;
            let Constant::Value { value, ty } = &plan.constants[default.0 as usize] else {
                return Err(invalid());
            };
            let public = access.labels.public();
            let label = access
                .classes
                .iter()
                .find(|(_, v)| **v == public)
                .map(|(&id, _)| id)
                .ok_or_else(invalid)?;
            let datum = crate::eval::constant_datum(value, &public);
            let value = crate::client::encode_field(plan, *ty, &datum).map_err(|_| invalid())?;
            bind(
                &mut p,
                verified,
                id,
                Source::Value(Labeled { value, label }),
                &Shape::default(),
            )?;
        }
        Ok(p)
    }

    /// Rechecks authority on every creation, including hits in the site map.
    pub fn instantiate(
        &mut self,
        writer: &Writer<'_>,
        verified: &VerifiedPlan<'_>,
        access: &mut Access<'_>,
        creation: Creation<'_>,
        application: &Application,
        exports: impl FnMut(&Source) -> Result<Shape>,
    ) -> Result<Instance> {
        let reference = writer
            .pattern_reference(application.slot)?
            .ok_or_else(invalid)?;
        if creation.site != self.id
            || !writer.has_plan(verified.hash())?
            || writer.current_pattern(&reference)? != verified.hash()
        {
            return Err(invalid());
        }
        let p = self.prepare(verified, &reference, application, access, exports)?;
        access.check_inputs(verified.executable(), &p.reference())?;
        access.admit(&p.reference(), application.location)?;
        let instance = p.instantiate(writer, creation, |_, _| Ok(verified))?;
        writer.label_instance(instance.id, access.destination)?;
        Ok(instance)
    }
}

/// One application in a plan group. State is read only for the requested owners.
pub struct Applied {
    pub owner: super::Owner,
    pub reference: PatternReference,
    pub state: Labeled,
    pub existence: TimedLabel,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Projected {
    pub value: Labeled,
    pub existence: TimedLabel,
}

pub struct PerRowRef<'a> {
    pub site: &'a mut Site,
    pub partition: Partition<'a>,
    pub default: Labeled,
    pub fallback: Option<Labeled>,
}

impl PerRowRef<'_> {
    /// Projects one batch per installed plan. Only absence permits fallback.
    pub fn apply<F: FnMut(PlanHash) -> Result<Option<Vec<u8>>>>(
        &mut self,
        snapshot: &Snapshot<'_>,
        plans: &mut Plans<F>,
        access: &mut Access<'_>,
        rows: &[(Id, Application)],
        mut exports: impl FnMut(&Source) -> Result<Shape>,
        mut evaluate: impl FnMut(&VerifiedPlan<'_>, &FieldMap, &[Applied]) -> Result<Vec<Labeled>>,
    ) -> Result<Vec<Projected>> {
        let mut references = BTreeMap::new();
        let mut input = vec![];
        for (owner, app) in rows {
            if let std::collections::btree_map::Entry::Vacant(entry) = references.entry(app.slot) {
                let reference = snapshot.pattern_reference(app.slot)?.ok_or_else(invalid)?;
                let hash = snapshot.current_pattern(&reference)?;
                entry.insert((hash, reference));
            }
            let (hash, reference) = &references[&app.slot];
            access.observe(reference, app.location)?;
            input.push((*hash, (*owner, app)));
        }
        super::grouped(
            input,
            |hash, group| {
                if !plans.available(hash)? {
                    let value = self
                        .fallback
                        .clone()
                        .ok_or(Error::Format("Missing required pattern"))?;
                    access.read(value.label)?;
                    return group
                        .into_iter()
                        .map(|(_, app)| {
                            Ok(Projected {
                                value: value.clone(),
                                existence: access
                                    .observe(&references[&app.slot].1, app.location)?,
                            })
                        })
                        .collect();
                }
                plans.run(hash, |verified| {
                    let lineage = verified.executable().header.lineage;
                    let state = State {
                        lineage,
                        site: self.site.id,
                        default: self.default.clone(),
                    };
                    let owners = group.iter().map(|v| v.0).collect::<Vec<_>>();
                    let values = state.window(snapshot, self.partition, &owners)?;
                    let mut applied = vec![];
                    for ((row, app), state) in group.into_iter().zip(values) {
                        access.read(state.label)?;
                        let reference = self
                            .site
                            .prepare(
                                verified,
                                &references[&app.slot].1,
                                app,
                                access,
                                &mut exports,
                            )?
                            .reference();
                        access.check_inputs(verified.executable(), &reference)?;
                        let choice = access.observe(&reference, app.location)?;
                        let existence = access
                            .labels
                            .join_ids(&choice, &access.classes[&state.label])
                            .map_err(|_| invalid())?;
                        applied.push(Applied {
                            owner: super::Owner {
                                row,
                                site: self.site.id,
                                pattern: lineage,
                            },
                            reference,
                            state,
                            existence,
                        });
                    }
                    let result = evaluate(verified, self.site.check(verified)?, &applied)?;
                    if result.len() != applied.len() {
                        return Err(invalid());
                    }
                    result
                        .into_iter()
                        .zip(applied)
                        .map(|(value, item)| {
                            access.read(value.label)?;
                            Ok(Projected {
                                value,
                                existence: item.existence,
                            })
                        })
                        .collect()
                })
            },
            invalid,
        )
    }
}

/// Restores a host-created instance's closed handle bindings. Portable references
/// cannot mint handles by encoding an address in a value or field link.
pub fn restore_handles(
    snapshot: &Snapshot<'_>,
    instance: Instance,
    verified: &VerifiedPlan<'_>,
    mut class: impl FnMut(u32) -> Result<TimedLabel>,
) -> Result<PlanTable<InputId, crate::Datum>> {
    if instance.plan != verified.hash() || instance.lineage != verified.header.lineage {
        return Err(invalid());
    }
    let mut inputs = PlanTable::new();
    for (input, binding) in snapshot.authenticated_bindings(instance)? {
        let def = verified.inputs.get(&input).ok_or_else(invalid)?;
        let ty = &verified.types[def.ty.0 as usize];
        if !binding.fields.is_empty() || binding.allow_skip {
            return Err(invalid());
        }
        let (address, label) = match (&binding.source, ty) {
            (
                Source::Instance(target),
                TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                },
            ) if target.interface == interface.0 => (target.instance, target.label),
            (
                Source::Verb(v),
                TypeDef::Reference {
                    kind: RefKind::Verb { signature },
                },
            ) if v.target.interface == signature.0
                && instance.owner == Some(Id::from_bytes(v.statement)) =>
            {
                (v.handle, v.target.label)
            }
            _ => return Err(invalid()),
        };
        let value = crate::Value::Reference(crate::Reference::Handle(Id::from_bytes(address)));
        inputs.insert(input, crate::Datum::new(value, class(label)?));
    }
    Ok(inputs)
}
