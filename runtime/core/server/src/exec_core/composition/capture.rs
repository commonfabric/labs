//! Installs captured verb endpoints alongside their owner, indexed by provider input.

use super::*;
use commonfabric_core_store::{
    binding::{Result as StoreResult, Writer},
    instances::{Binding, Instance, InstanceSource, Source, VerbSource},
};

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
    /// Resolves a handle-only application. The endpoint registry is supplied by
    /// the authenticated space writer.
    pub fn capture(
        &self,
        host: &Declaration,
        child: &Declaration,
        entry: &commonfabric_core_exec::runtime::Staged,
        endpoints: &BTreeMap<Id, PlanHash>,
        mut class: impl FnMut(&commonfabric_core_kernel::TimedLabel) -> HostResult<u32>,
    ) -> HostResult<Captured> {
        let Change::CreateInstance { target, instance } = &entry.change else {
            return Err("Expected creation".into());
        };
        let (
            Value::Reference(Reference::Pattern { bindings, .. }),
            Value::Reference(Reference::Handle(id)),
        ) = (&*target.value, &*instance.value)
        else {
            return Err("Invalid creation".into());
        };
        let Destination::Instance(site) = entry.destination else {
            return Err("Missing site".into());
        };
        if self.hash != host.plan.hash() {
            return Err("Unknown configured plan".into());
        }
        let Some(SubPlanTarget::Reference { interface }) =
            host.plan.sub_plans.get(&site).map(|s| &s.target)
        else {
            return Err("Missing contract".into());
        };
        // The pattern can have changed since it was bound (DATA-74, DATA-78).
        if !host.plan.accepts_slot(*interface, &child.plan) {
            return Err("Wrong pattern interface".into());
        }
        let contract = &host.plan.interface.requires[interface];
        let signatures = host
            .plan
            .interface
            .verb_captures
            .get(&site)
            .ok_or("Missing capture")?;
        let [(&handle, (capture, row))] = entry.bound_verbs.iter().collect::<Vec<_>>()[..] else {
            return Err("Expected a single owner".into());
        };
        let Value::Reference(Reference::Row(owner)) = &*row.value else {
            return Err("Expected statement".into());
        };
        if !self.world.rows.contains_key(owner) || signatures.len() != 1 {
            return Err("Missing statement".into());
        }
        let instance = Instance {
            id: *id,
            owner: Some(owner.id),
            lineage: child.plan.header.lineage,
            plan: child.plan.hash(),
        };
        let mut inputs = PlanTable::new();
        let mut captured = false;
        for (&key, v) in bindings {
            let Value::Reference(Reference::Handle(address)) = &*v.value else {
                return Err("Expected bound handle".into());
            };
            let input = child.contract_input(ExportFieldId(key.0))?;
            let label = class(&v.label)?;
            let endpoint = |instance: Id, provider: PlanHash, interface| InstanceSource {
                instance: *instance.as_bytes(),
                provider: provider.0,
                consumer: child.plan.hash().0,
                input: input.0,
                interface,
                label,
            };
            let source = match &child.plan.types[child.plan.inputs[&input].ty.0 as usize] {
                TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } => Source::Instance(endpoint(
                    *address,
                    *endpoints.get(address).ok_or("Unknown endpoint")?,
                    interface.0,
                )),
                TypeDef::Reference {
                    kind: RefKind::Verb { signature },
                } if *address == handle && signatures.get(&key) == Some(capture) => {
                    let given = contract.inputs.get(&ExportFieldId(key.0));
                    if !given.is_some_and(|given| {
                        let input = child.plan.inputs[&input].ty;
                        child.plan.accepts_export(input, &host.plan, given.ty.ty)
                    }) {
                        return Err("Wrong verb signature".into());
                    }
                    captured = true;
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
                _ => return Err("Invalid captured input".into()),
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
                return Err("Ambiguous input".into());
            }
        }
        if !captured {
            return Err("Unbound verb".into());
        }
        if child.lacks_input(&inputs) {
            return Err("Unbound input".into());
        }
        Ok(Captured { instance, inputs })
    }
}
