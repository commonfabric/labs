//! Configured references retain the pattern and immutable input addresses. A
//! caller cannot supply an intern slot or a number of a reference.

use super::*;
use crate::{exec_core::composition::Declaration, http::PlanAssets, protocol::ReasonClass};
use commonfabric_core_exec::{Datum, Reference, RowKey, Value};
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::TimedLabel;
use commonfabric_core_store::{
    binding::{self, Writer},
    instances::{InstanceSource, Labeled, PatternReference, StateKey},
    schema::Value as Stored,
};
use compose::Program;
use std::{collections::btree_map::Entry, sync::Arc};

#[derive(PartialEq, Eq)]
pub(super) struct Configuration {
    origin: Id,
    site: SubPlanUseId,
    reference: PatternReference,
}

fn key(lineage: LineageId) -> StateKey<'static> {
    StateKey {
        lineage,
        site: SiteId(commonfabric_core_ir::bundle::content_hash(
            b"CF/directory/pattern/1",
        )),
        partition: b"",
    }
}

impl Configuration {
    /// Describes a reference for the store. `source` is the plan that bound it.
    pub(super) fn new(
        live: &Live,
        peer: &Peer,
        source: &InstancePlan,
        origin: &Origin,
        class: impl Fn(&TimedLabel) -> Option<u32>,
    ) -> Option<Self> {
        let described = |reference| Self {
            origin: origin.supplier,
            site: origin.site,
            reference,
        };
        if let Some(record) = &origin.record {
            return Some(described(record.clone()));
        }
        let mut inputs = BTreeMap::new();
        for (input, datum) in &origin.bindings {
            let Value::Reference(Reference::Handle(id)) = *datum.value else {
                return None;
            };
            let provider = live.instance_plan(peer, *id.as_bytes(), None)?;
            let label = class(&datum.label)?;
            let interface = source.plan.interface.requires.values().find_map(|c| {
                let field = c.inputs.get(&ExportFieldId(input.0))?;
                let TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } = source.plan.types[field.ty.ty.0 as usize]
                else {
                    return None;
                };
                Some(interface.0)
            })?;
            inputs.insert(
                input.0,
                Binding {
                    source: Source::Instance(InstanceSource {
                        instance: *id.as_bytes(),
                        provider: provider.hash.0,
                        consumer: source.hash.0,
                        input: input.0,
                        interface,
                        label,
                    }),
                    fields: Default::default(),
                    allow_skip: false,
                },
            );
        }
        Some(described(PatternReference {
            home: live.core.space_id(),
            hash: origin.hash.0,
            lineage: origin.lineage.0,
            inputs,
        }))
    }

    pub(super) fn value(&self) -> Result<Stored, ReasonClass> {
        Ok(Stored::Ref(
            self.reference.digest().map_err(|_| ReasonClass::Invalid)?,
        ))
    }

    pub(super) fn save(&self, w: &Writer<'_>, lineage: LineageId) -> binding::Result<()> {
        let slot = w.intern_pattern(&self.reference)?;
        let meta = Labeled {
            value: Stored::Record(
                [
                    (0, Stored::Int(slot)),
                    (1, Stored::Ref(*self.origin.as_bytes())),
                    (2, Stored::Int(self.site.0.into())),
                ]
                .into(),
            ),
            label: 0,
        };
        w.handle_state(
            key(lineage),
            Id::from_bytes(self.reference.digest()?),
            &meta,
            |_, _| Ok(meta.clone()),
        )
    }
}

/// A pattern reference that an instance has bound. It names a pattern of its
/// author's source, and needs nothing from the instance that supplied it
/// (DATA-72).
#[derive(Clone)]
pub(super) struct Origin {
    pub lineage: LineageId,
    /// The pattern that the reference was made from.
    pub hash: PlanHash,
    pub bindings: BTreeMap<InputId, Datum>,
    /// The place in the supplier's plan that names the pattern.
    pub site: SubPlanUseId,
    pub supplier: Id,
    /// The stored form. Absent until an instance stores the reference.
    pub record: Option<PatternReference>,
    /// The key of the record in the world's own source. Absent if an event has just
    /// brought the reference.
    pub digest: Option<[u8; 32]>,
}

impl Origin {
    /// Describes a reference that an instance of `plan` binds to one of the
    /// patterns of its own source.
    fn own(
        plan: &ExecutablePlan,
        instance: Id,
        site: SubPlanUseId,
        bindings: &BTreeMap<InputId, Datum>,
    ) -> Option<Self> {
        let SubPlanTarget::Plan { hash } = plan.sub_plans.get(&site)?.target else {
            return None;
        };
        Some(Self {
            lineage: plan.header.lineage,
            hash,
            bindings: bindings.clone(),
            site,
            supplier: instance,
            record: None,
            digest: None,
        })
    }

    /// References with the same content are equal. Who bound an input is part of
    /// the content, and the place is not (DATA-72).
    fn same(&self, other: &Self) -> bool {
        (self.lineage, self.hash) == (other.lineage, other.hash) && self.bindings == other.bindings
    }

    /// Derives a number from the content, so that a page gets the same one each
    /// time that it is read. A lock counts the numbers of a plan's own patterns up
    /// from one. The highest bit keeps the two apart, so that a number of another
    /// instance's world never names a pattern of this one.
    fn number(&self, attempt: u32, labels: &LabelDictionary) -> SubPlanUseId {
        let mut content = b"CF/directory/reference/1".to_vec();
        content.extend(self.lineage.0);
        content.extend(self.hash.0);
        content.extend(attempt.to_le_bytes());
        for (input, bound) in &self.bindings {
            content.extend(input.0.to_le_bytes());
            if let Value::Reference(Reference::Handle(id)) = &*bound.value {
                content.extend(id.as_bytes());
            }
            // `Origins::add` compares the labels, so one without this form costs
            // another attempt at most.
            if let Ok(label) = labels.resolve(&bound.label)
                && let Ok(label) = serde_json::to_vec(&bindings::portable(label))
            {
                content.extend(label);
            }
        }
        let [a, b, c, d, ..] = commonfabric_core_ir::bundle::content_hash(&content);
        SubPlanUseId(u32::from_le_bytes([a, b, c, d]) | 1 << 31)
    }

    /// The instances that a page depends on when it applies the reference.
    pub(super) fn instances(&self) -> impl Iterator<Item = [u8; 32]> + '_ {
        let bound = self.bindings.values().filter_map(|v| match &*v.value {
            Value::Reference(Reference::Handle(id)) => Some(*id.as_bytes()),
            _ => None,
        });
        bound.chain([*self.supplier.as_bytes()])
    }
}

/// The pattern references that a world has from other instances, by the number
/// that it knows each of them by. The number that a reference has in the plan of
/// its author is not enough: one place there can give several references with
/// other inputs, and two authors can use one number.
#[derive(Default)]
pub(super) struct Origins {
    known: BTreeMap<SubPlanUseId, Origin>,
    stored: BTreeMap<[u8; 32], SubPlanUseId>,
}

impl Origins {
    /// Adds a reference and returns its number, which is none of the numbers `own`
    /// that the world's plan gives to its own patterns.
    pub(super) fn add<T>(
        &mut self,
        own: &BTreeMap<SubPlanUseId, T>,
        origin: Origin,
        labels: &LabelDictionary,
    ) -> SubPlanUseId {
        let mut attempt = 0;
        loop {
            let number = origin.number(attempt, labels);
            attempt += 1;
            match self.known.get(&number) {
                Some(known) if known.same(&origin) => return number,
                None if !own.contains_key(&number) => {
                    self.stored
                        .extend(origin.digest.map(|digest| (digest, number)));
                    self.known.insert(number, origin);
                    return number;
                }
                _ => {}
            }
        }
    }

    /// Finds a reference that a value of the world holds. `own` is the world's plan
    /// and its instance.
    pub(super) fn find(
        &self,
        number: SubPlanUseId,
        bindings: &BTreeMap<InputId, Datum>,
        (plan, instance): (&ExecutablePlan, Id),
    ) -> Option<Origin> {
        match self.known.get(&number) {
            Some(known) if known.bindings == *bindings => Some(known.clone()),
            Some(_) => None,
            None => Origin::own(plan, instance, number, bindings),
        }
    }

    /// Finds a reference that the world has from the store or from an event.
    pub(super) fn get(&self, number: SubPlanUseId) -> Option<&Origin> {
        self.known.get(&number)
    }
}

pub(super) struct Loaded {
    digest: [u8; 32],
    reference: PatternReference,
    row: RowKey,
    field: FieldId,
    interface: InterfaceId,
    site: SubPlanUseId,
    supplier: Id,
}

pub(super) fn extract(
    reader: &mut commonfabric_core_store::binding::Reader,
    plan: &ExecutablePlan,
    rows: &mut [ConfirmedRow],
) -> Option<Vec<Loaded>> {
    let mut result = Vec::new();
    for r in rows {
        for (&field, def) in &plan.relations[&r.relation].fields {
            let TypeDef::Reference {
                kind: RefKind::PatternRef { interface },
            } = plan.types[def.ty.ty.0 as usize]
            else {
                continue;
            };
            let Some(stored) = r.row.fields.remove(&field.0) else {
                continue;
            };
            let Stored::Ref(digest) = stored else {
                return None;
            };
            let id = Id::from_bytes(digest);
            let values = reader
                .read(|s| s.owned_state(key(plan.header.lineage), &[id]))
                .ok()?;
            let Stored::Record(m) = &values.get(&id)?.value else {
                return None;
            };
            let (Stored::Int(slot), Stored::Ref(supplier), Stored::Int(site)) =
                (m.get(&0)?, m.get(&1)?, m.get(&2)?)
            else {
                return None;
            };
            let site = SubPlanUseId((*site).try_into().ok()?);
            let reference = reader.read(|s| s.pattern_reference(*slot)).ok()??;
            if reference.digest().ok()? != digest {
                return None;
            }
            result.push(Loaded {
                digest,
                reference,
                row: RowKey {
                    relation: r.relation,
                    id: Id::from_bytes(r.row.id),
                },
                field,
                interface,
                site,
                supplier: Id::from_bytes(*supplier),
            });
        }
    }
    Some(result)
}

/// The patterns that references name, in the version of their source that the
/// space or the branch runs (DATA-78). A read looks up a source and a pattern once,
/// and only for a reference that it applies.
#[derive(Default)]
pub(super) struct Patterns {
    branch: Option<u64>,
    sources: BTreeMap<LineageId, Option<Program>>,
    patterns: BTreeMap<(LineageId, PlanHash), Option<Arc<Program>>>,
    /// The plans of the bound instances.
    providers: BTreeMap<PlanHash, Option<Arc<PlanAssets>>>,
    /// The bound instances as the branch has them.
    on_branch: BTreeMap<Id, Option<InstancePlan>>,
}

impl Patterns {
    /// The patterns as `branch` has them, or as the space has them.
    pub(super) fn on(branch: Option<u64>) -> Self {
        Self {
            branch,
            ..Default::default()
        }
    }

    /// Finds none if the reference cannot be used now: the source no longer has the
    /// pattern, or a bound instance does not give what it needs. Both can have
    /// changed since the reference was made (DATA-78, XSPACE-37).
    pub(super) fn find(
        &mut self,
        live: &Live,
        peer: &Peer,
        origin: &Origin,
    ) -> Option<Arc<Program>> {
        let branch = self.branch;
        let program = match self.patterns.entry((origin.lineage, origin.hash)) {
            Entry::Occupied(known) => known.into_mut(),
            Entry::Vacant(entry) => {
                let source = self.sources.entry(origin.lineage);
                let source = source.or_insert_with(|| running(live, peer, branch, origin.lineage));
                let found = source.as_ref().and_then(|source| {
                    source.with(origin.hash).or_else(|| {
                        let assets = &live.application;
                        let earlier = assets.assets(live.core.store(), origin.hash).ok()?;
                        source.successor(&earlier.entries.get(&origin.hash)?.installed.verified())
                    })
                });
                entry.insert(found.map(Arc::new))
            }
        };
        let program = program.clone()?;
        let mut bound = origin.bindings.iter();
        bound
            .all(|(&input, value)| self.fits(live, peer, &program.declaration(), input, value))
            .then_some(program)
    }

    /// Whether a bound instance is there and gives what the pattern needs.
    pub(super) fn fits(
        &mut self,
        live: &Live,
        peer: &Peer,
        pattern: &Declaration,
        input: InputId,
        value: &Datum,
    ) -> bool {
        let Value::Reference(Reference::Handle(id)) = *value.value else {
            return false;
        };
        let Ok(input) = pattern.contract_input(ExportFieldId(input.0)) else {
            return false;
        };
        let TypeDef::Reference {
            kind: RefKind::Instance { interface },
        } = pattern.plan.types[pattern.plan.inputs[&input].ty.0 as usize]
        else {
            return false;
        };
        if self.branch.is_some() {
            let provider = self.on_branch.entry(id);
            let provider =
                provider.or_insert_with(|| live.instance_plan(peer, *id.as_bytes(), self.branch));
            return provider.as_ref().is_some_and(|provider| {
                pattern
                    .plan
                    .accepts_mount(interface, &provider.plan.verified())
            });
        }
        let store = live.core.store();
        let Ok(Some(instance)) = store.read(|s| s.instance(id)) else {
            return false;
        };
        let assets = self.providers.entry(instance.plan);
        let assets = assets.or_insert_with(|| live.application.assets(store, instance.plan).ok());
        let provider = assets.as_ref().and_then(|a| a.entries.get(&instance.plan));
        live.core.live_instance(id)
            && provider.is_some_and(|provider| {
                let provider = provider.installed.verified();
                pattern.plan.accepts_mount(interface, &provider)
            })
    }
}

/// The source of a lineage in the version that the space or the branch runs.
fn running(live: &Live, peer: &Peer, branch: Option<u64>, lineage: LineageId) -> Option<Program> {
    let _held;
    let (hash, lock) = if let Some(branch) = branch {
        let view = live.private_branch(peer, branch)?;
        let image = crate::directory::branch::Image::load(live, view).ok()?;
        let version = image.version(lineage)?;
        let (hash, private) = version.binding_plan();
        if let Some(private) = private {
            // Lets `assets` find a plan that was saved on the branch only.
            let plans = &live.application.plans;
            _held = plans.private(live.core.store(), hash, private).ok()??;
        }
        (hash, version.lock.clone()?)
    } else {
        let hash = live.core.running(lineage)?.plan_hash;
        (hash, live.core.lineage_lock(lineage).ok()??)
    };
    let assets = live.application.assets(live.core.store(), hash).ok()?;
    Program::installed(assets, hash, &lock)
}

impl Loaded {
    /// Puts the reference into its row, whether or not it can be used.
    pub(super) fn restore(
        self,
        plan: &ExecutablePlan,
        world: &mut World,
        origins: &mut Origins,
        classes: &LabelStore,
        labels: &mut LabelDictionary,
    ) -> Option<()> {
        // The world has no row that has expired.
        let Some(row) = world.rows.get_mut(&self.row) else {
            return Some(());
        };
        let use_id = match origins.stored.get(&self.digest) {
            Some(&number) => number,
            None => {
                let mut bindings = BTreeMap::new();
                for (&input, binding) in &self.reference.inputs {
                    let Source::Instance(edge) = &binding.source else {
                        return None;
                    };
                    let label = labels
                        .intern(bindings::portable(classes.class_shape(edge.label)?)?)
                        .ok()?;
                    let id = Id::from_bytes(edge.instance);
                    let value = Value::Reference(Reference::Handle(id));
                    bindings.insert(InputId(input), Datum::new(value, label));
                }
                let origin = Origin {
                    lineage: LineageId(self.reference.lineage),
                    hash: PlanHash(self.reference.hash),
                    bindings,
                    site: self.site,
                    supplier: self.supplier,
                    record: Some(self.reference),
                    digest: Some(self.digest),
                };
                origins.add(&plan.sub_plans, origin, labels)
            }
        };
        let v = row.fields.get_mut(&self.field)?;
        let bindings = origins.get(use_id)?.bindings.clone();
        *v = Datum::new(
            Value::Reference(Reference::Pattern { use_id, bindings }),
            v.label.clone(),
        );
        world.patterns.insert(
            use_id,
            (origins.get(use_id)?.lineage, origins.get(use_id)?.hash),
        );
        // Many rows can hold one reference.
        let admitted = world.configured.entry((self.interface, use_id));
        admitted.or_insert_with(|| v.clone());
        Some(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_kernel::{IntegrityAtom, Label};

    #[test]
    fn a_reference_has_a_number_for_its_content() {
        let mut labels = LabelDictionary::default();
        let by = |labels: &mut LabelDictionary, person: &str| {
            let author = IntegrityAtom::AuthoredBy {
                sender: person.into(),
                message_id: None,
            };
            let label = Label {
                integrity: vec![author],
                ..Default::default()
            };
            labels.intern(label).unwrap()
        };
        let (ada, ben) = (
            by(&mut labels, "did:key:ada"),
            by(&mut labels, "did:key:ben"),
        );
        let origin = |lineage: u8, bound: u8, label: &TimedLabel| {
            let handle = Value::Reference(Reference::Handle(Id::from_bytes([bound; 32])));
            Origin {
                lineage: LineageId([lineage; 32]),
                site: SubPlanUseId(lineage.into()),
                hash: PlanHash([7; 32]),
                bindings: [(InputId(0), Datum::new(handle, label.clone()))].into(),
                supplier: Id::from_bytes([1; 32]),
                record: None,
                digest: None,
            }
        };
        let none = BTreeMap::<SubPlanUseId, ()>::new();
        let mut origins = Origins::default();
        let first = origins.add(&none, origin(9, 1, &ada), &labels);
        // Another bound instance, the same pattern of another source, and another
        // person who bound the same instance.
        for other in [origin(9, 2, &ada), origin(8, 1, &ada), origin(9, 1, &ben)] {
            let number = origins.add(&none, other, &labels);
            assert_ne!(number, first);
        }
        assert_eq!(origins.known.len(), 4);
        assert!(origins.known.keys().all(|number| number.0 >= 1 << 31));
        assert_eq!(origins.add(&none, origin(9, 1, &ada), &labels), first);

        // A world that uses the number for a pattern of its own chooses another.
        let own = [(first, ())].into();
        let mut origins = Origins::default();
        let moved = origins.add(&own, origin(9, 1, &ada), &labels);
        assert_ne!(moved, first);
        assert!(origins.get(first).is_none() && origins.get(moved).is_some());
    }
}
