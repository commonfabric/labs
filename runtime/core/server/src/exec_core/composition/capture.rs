//! Installs captured verb endpoints alongside their owner, indexed by provider input.

use super::*;
use commonfabric_core_store::{
    binding::{Result as StoreResult, Writer},
    instances::{Binding, Instance, InstanceSource, Labeled, Source, VerbSource},
};

/// A stored reference can outlive the pattern or one of its providers.
/// An error reading the store says nothing about either of them.
#[derive(Debug)]
pub enum CaptureError {
    Gone,
    Unavailable,
    Invalid,
    Fault(Box<dyn std::error::Error + Send + Sync>),
}

impl CaptureError {
    pub(crate) fn fault(error: impl Into<Box<dyn std::error::Error + Send + Sync>>) -> Self {
        Self::Fault(error.into())
    }
}

pub struct Captured {
    pub instance: Instance,
    pub inputs: PlanTable<InputId, Binding>,
}

impl Captured {
    pub fn install(&self, writer: &Writer<'_>) -> StoreResult<()> {
        writer.create_instance(self.instance, &self.inputs)
    }
}

impl Frame {
    /// Resolves the creation of an instance from a pattern reference. The
    /// authenticated space writer supplies the endpoint registry. `class` numbers
    /// the label that covers a value and what it holds.
    pub fn capture(
        &self,
        host: &Declaration,
        child: &Declaration,
        entry: &commonfabric_core_exec::runtime::Staged,
        endpoints: &BTreeMap<Id, PlanHash>,
        labels: &mut LabelDictionary,
        mut class: impl FnMut(&commonfabric_core_kernel::FactoredLabel) -> HostResult<u32>,
    ) -> Result<Captured, CaptureError> {
        let Change::CreateInstance { target, instance } = &entry.change else {
            return Err(CaptureError::fault("Expected creation"));
        };
        let (
            Value::Reference(Reference::Pattern { bindings, .. }),
            Value::Reference(Reference::Handle(id)),
        ) = (&*target.value, &*instance.value)
        else {
            return Err(CaptureError::fault("Invalid creation"));
        };
        let Destination::Instance(site) = entry.destination else {
            return Err(CaptureError::fault("Missing site"));
        };
        if self.hash != host.plan.hash() {
            return Err(CaptureError::Invalid);
        }
        let Some(SubPlanTarget::Reference { interface }) =
            host.plan.sub_plans.get(&site).map(|s| &s.target)
        else {
            return Err(CaptureError::Invalid);
        };
        // The pattern can have changed since it was bound (DATA-74, DATA-78).
        if !host.plan.accepts_slot(*interface, &child.plan) {
            return Err(CaptureError::Invalid);
        }
        let contract = &host.plan.interface.requires[interface];
        let signatures = host.plan.interface.verb_captures.get(&site);
        // An instance with a bound verb belongs to the row that the verb acts on.
        let mut owner = None;
        for (_, row) in entry.bound_verbs.values() {
            let Value::Reference(Reference::Row(row)) = &*row.value else {
                return Err(CaptureError::fault("Expected statement"));
            };
            if !self.world.rows.contains_key(row) {
                return Err(CaptureError::Gone);
            }
            if owner.is_some_and(|owner| owner != row) {
                return Err(CaptureError::fault("Expected a single owner"));
            }
            owner = Some(row);
        }
        let instance = Instance {
            id: *id,
            owner: owner.map(|row| row.id),
            lineage: child.plan.header.lineage,
            plan: child.plan.hash(),
        };
        let mut inputs = PlanTable::new();
        let mut verbs = 0;
        for (&key, v) in bindings {
            if matches!(*v.value, Value::Undefined) {
                // An absent value has no stored form that could keep a label.
                if !labels.is_public(&v.label) {
                    return Err(CaptureError::Invalid);
                }
                continue;
            }
            let input = child
                .contract_input(ExportFieldId(key.0))
                .map_err(|_| CaptureError::Invalid)?;
            // A stored input has one label for the whole value, including
            // the choice and the handle of an optional endpoint.
            let covering = v.joined_label(labels).map_err(CaptureError::fault)?;
            let label = class(labels.resolve(&covering).map_err(CaptureError::fault)?)
                .map_err(CaptureError::fault)?;
            let ty = child.plan.inputs[&input].ty;
            let given = contract.inputs.get(&ExportFieldId(key.0));
            let present = |plan: &ExecutablePlan, ty: TypeId| match plan.types[ty.0 as usize] {
                TypeDef::Optional { value } => value,
                _ => ty,
            };
            let ours = present(&child.plan, ty);
            let fits = given.is_some_and(|given| {
                child
                    .plan
                    .accepts_export(ours, &host.plan, present(&host.plan, given.ty.ty))
            });
            let endpoint = |instance: Id, provider: PlanHash, interface| InstanceSource {
                instance: *instance.as_bytes(),
                provider: provider.0,
                consumer: child.plan.hash().0,
                input: input.0,
                interface,
                label,
            };
            // A present optional endpoint needs the same checks as a required
            // one. Its label covers both the choice and the handle.
            let value = match &*v.value {
                Value::Some(inner) if ours != ty => &*inner.value,
                value => value,
            };
            let source = match (&child.plan.types[ours.0 as usize], value) {
                (
                    TypeDef::Reference {
                        kind: RefKind::Instance { interface },
                    },
                    Value::Reference(Reference::Handle(address)),
                ) => Source::Instance(endpoint(
                    *address,
                    *endpoints.get(address).ok_or(CaptureError::Gone)?,
                    interface.0,
                )),
                (
                    TypeDef::Reference {
                        kind: RefKind::Verb { signature },
                    },
                    Value::Reference(Reference::Handle(handle)),
                ) => {
                    let capture = entry.bound_verbs.get(handle).map(|(capture, _)| capture);
                    let (Some(capture), Some(owner)) = (capture, owner) else {
                        return Err(CaptureError::Invalid);
                    };
                    if !fits || signatures.and_then(|s| s.get(&key)) != Some(capture) {
                        return Err(CaptureError::Invalid);
                    }
                    verbs += 1;
                    Source::Verb(Box::new(VerbSource {
                        target: endpoint(self.instance, self.hash, signature.0),
                        handle: *handle.as_bytes(),
                        handler: capture.handler.0,
                        captured_input: capture.input.0,
                        relation: owner.relation.0,
                        statement: *owner.id.as_bytes(),
                        principal: self.actor.principal.clone(),
                        session: self.actor.id.clone(),
                    }))
                }
                (TypeDef::Reference { .. }, _) => return Err(CaptureError::Invalid),
                _ if !fits => return Err(CaptureError::Invalid),
                _ => Source::Value(Labeled {
                    value: client::encode_field(&child.plan, ty, v)
                        .map_err(|_| CaptureError::Invalid)?,
                    label,
                }),
            };
            if inputs
                .insert(
                    input,
                    Binding {
                        source,
                        fields: Default::default(),
                        allow_skip: false,
                    },
                )
                .is_some()
            {
                return Err(CaptureError::Invalid);
            }
        }
        if verbs != signatures.map_or(0, |signatures| signatures.len()) {
            return Err(CaptureError::Invalid);
        }
        if child.lacks_input(&inputs) {
            return Err(CaptureError::Invalid);
        }
        Ok(Captured { instance, inputs })
    }
}
