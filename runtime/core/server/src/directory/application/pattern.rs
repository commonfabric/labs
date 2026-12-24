//! Configured references retain the supplying plan and immutable input
//! addresses. A caller cannot supply an intern slot or a subplan number.

use super::*;
use crate::{plans::verified::SpacePlans, protocol::ReasonClass};
use commonfabric_core_exec::{Datum, Reference, RowKey, Value};
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_store::{
    binding::{self, Writer},
    instances::{InstanceSource, Labeled, PatternReference, StateKey},
    schema::Value as Stored,
};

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
    pub(super) fn new(
        live: &Live,
        peer: &Peer,
        source: &InstancePlan,
        origin: [u8; 32],
        value: &Datum,
        labels: &LabelDictionary,
        classes: &LabelStore,
    ) -> Option<Self> {
        let Value::Reference(Reference::Pattern { use_id, bindings }) = &*value.value else {
            return None;
        };
        let SubPlanTarget::Plan { hash } = source.plan.sub_plans.get(use_id)?.target else {
            return None;
        };
        let mut inputs = BTreeMap::new();
        for (input, datum) in bindings {
            let Value::Reference(Reference::Handle(id)) = *datum.value else {
                return None;
            };
            let provider = live.instance_plan(peer, *id.as_bytes(), None)?;
            let label = classes.find_class(labels.resolve(&datum.label).ok()?)?;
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
        Some(Self {
            origin: Id::from_bytes(origin),
            site: *use_id,
            reference: PatternReference {
                home: live.core.space_id(),
                hash: hash.0,
                lineage: source.plan.header.lineage.0,
                inputs,
            },
        })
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

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct Origin {
    pub id: Id,
    pub digest: [u8; 32],
}

pub(super) struct Loaded {
    digest: [u8; 32],
    row: RowKey,
    field: FieldId,
    interface: InterfaceId,
    site: SubPlanUseId,
    inputs: BTreeMap<u32, Binding>,
    origin: Id,
}

pub(super) fn extract(
    store: &Store,
    plans: &SpacePlans,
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
            let values = store
                .read(|s| s.owned_state(key(plan.header.lineage), &[id]))
                .ok()?;
            let Stored::Record(m) = &values.get(&id)?.value else {
                return None;
            };
            let (Stored::Int(slot), Stored::Ref(origin), Stored::Int(site)) =
                (m.get(&0)?, m.get(&1)?, m.get(&2)?)
            else {
                return None;
            };
            let site = SubPlanUseId((*site).try_into().ok()?);
            let origin = Id::from_bytes(*origin);
            let reference = store.read(|s| s.pattern_reference(*slot)).ok()??;
            if reference.digest().ok()? != digest {
                return None;
            }
            let source = store.read(|s| s.instance(origin)).ok()??;
            let bytes = store.read(|s| s.plan_bytes(source.plan)).ok()??;
            let source_plan = plans.declared(store, source.plan, &bytes)?;
            if source.lineage.0 != reference.lineage
                || source_plan.sub_plans.get(&site)?.target
                    != (SubPlanTarget::Plan {
                        hash: PlanHash(reference.hash),
                    })
            {
                return None;
            }
            result.push(Loaded {
                digest,
                row: RowKey {
                    relation: r.relation,
                    id: Id::from_bytes(r.row.id),
                },
                field,
                interface,
                site,
                inputs: reference.inputs,
                origin,
            });
        }
    }
    Some(result)
}

impl Loaded {
    pub(super) fn restore(
        self,
        live: &Live,
        world: &mut World,
        origins: &mut BTreeMap<SubPlanUseId, Origin>,
        classes: &LabelStore,
        labels: &mut LabelDictionary,
    ) -> Option<()> {
        if !live.core.live_instance(self.origin) {
            return None;
        }
        let origin = Origin {
            id: self.origin,
            digest: self.digest,
        };
        if origins
            .insert(self.site, origin)
            .is_some_and(|prior| prior != origin)
        {
            return None;
        }
        let mut bindings = BTreeMap::new();
        for (i, b) in self.inputs {
            let Source::Instance(edge) = b.source else {
                return None;
            };
            let id = Id::from_bytes(edge.instance);
            if !live.core.live_instance(id)
                || live.core.store().read(|s| s.instance(id)).ok()??.plan.0 != edge.provider
            {
                return None;
            }
            let label = labels
                .intern(bindings::portable(classes.class_shape(edge.label)?)?)
                .ok()?;
            bindings.insert(
                InputId(i),
                Datum::new(Value::Reference(Reference::Handle(id)), label),
            );
        }
        let v = world.rows.get_mut(&self.row)?.fields.get_mut(&self.field)?;
        *v = Datum::new(
            Value::Reference(Reference::Pattern {
                use_id: self.site,
                bindings,
            }),
            v.label.clone(),
        );
        if let Some(old) = world
            .configured
            .insert((self.interface, self.site), v.clone())
            && old != *v
        {
            return None;
        }
        Some(())
    }
}
