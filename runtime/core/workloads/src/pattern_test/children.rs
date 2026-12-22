//! Links handler-created instances to their verified provider and projects
//! committed child exports under the current test actor's clearance.

use super::*;
use commonfabric_core_exec::{
    Reference,
    runtime::{Destination, Staged},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_server::{
    directory::Child,
    exec_core::composition::{Declaration, Frame, Lock, State},
};
use commonfabric_core_store::labels::LabelStore;

pub(super) struct Created {
    provider: usize,
    state: State,
}

pub(super) struct Children {
    imports: Vec<InstalledPlan>,
    lock: Lock,
    committed: Map<Id, Created>,
}

impl Children {
    pub(super) fn new(source: &Pattern, imports: Vec<InstalledPlan>) -> Result<Self> {
        let lock = Lock::parse(std::str::from_utf8(&source.lock).map_err(debug)?).map_err(debug)?;
        Ok(Self {
            imports,
            lock,
            committed: Map::new(),
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.committed.is_empty()
    }

    pub(super) fn insert(&mut self, child: Created) {
        self.committed.insert(child.state.id, child);
    }
}

impl Instance<'_> {
    pub(super) fn declaration(&self, index: usize) -> Result<Declaration<'_>> {
        Ok(Declaration {
            plan: self
                .children
                .imports
                .get(index)
                .unwrap_or(&self.plan)
                .verified(),
            lock: &self.children.lock,
            name: &self.source.plans[index].root,
        })
    }

    pub(super) fn stage_child(
        &self,
        entry: &Staged,
        world: &World,
        labels: &LabelDictionary,
        store: &Store,
    ) -> Result<(Child, Created)> {
        let parent = self.declaration(self.children.imports.len())?;
        let Destination::Instance(site) = entry.destination else {
            return Err("missing creation site".into());
        };
        let SubPlanTarget::Plan { hash } = parent
            .plan
            .sub_plans
            .get(&site)
            .ok_or("missing creation site")?
            .target
        else {
            return Err("expected a linked child".into());
        };
        let provider = self
            .children
            .imports
            .iter()
            .position(|plan| plan.verified().hash() == hash)
            .ok_or("missing child plan")?;
        let (pending, state) = Child::linked(
            &parent,
            &self.declaration(provider)?,
            self.id,
            entry,
            world,
            labels,
            &LabelStore::open(store).map_err(debug)?,
        )
        .map_err(debug)?;
        Ok((pending, Created { provider, state }))
    }

    pub(super) fn project_children(
        &self,
        snap: &mut execution::Snapshot,
        labels: &mut LabelDictionary,
    ) -> Result<()> {
        let actor = &snap.browser;
        let policy = &snap.policy;
        if self.children.committed.is_empty() {
            return Ok(());
        }
        let parent = self.declaration(self.children.imports.len())?;
        let mut host = Frame::directory(
            parent.plan.hash(),
            Id::from_bytes(self.id),
            actor.clone(),
            snap.session.clone(),
            std::mem::take(&mut snap.world),
            0,
        );
        let mut counters = Default::default();
        let mut edges = vec![];
        for (key, row) in &host.world.rows {
            for (&field, value) in &row.fields {
                let ty = parent.plan.relations[&key.relation].fields[&field].ty.ty;
                if let TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } = parent.plan.types[ty.0 as usize]
                    && let Value::Reference(Reference::Handle(id)) = *value.value
                    && let Some(child) = self.children.committed.get(&id)
                {
                    edges.push((key.clone(), field, interface, child));
                }
            }
        }
        for (key, field, interface, child) in edges {
            let provider = self.declaration(child.provider)?;
            let frame = child
                .state
                .snapshot_for(&provider, actor, policy, labels)
                .map_err(debug)?;
            if let Some(role) = policy.viewer_role {
                host.world.instance_roles.insert(
                    child.state.id,
                    (actor.principal.as_str().into(), role, labels.public()),
                );
            }
            for (&export, required) in &parent.plan.interface.requires[&interface].outputs {
                let slot = (child.state.id, interface, Some(export));
                let row = &host.world.rows[&key];
                let mark = labels
                    .join_ids(&row.existence, &row.fields[&field].label)
                    .map_err(debug)?;
                let Some(name) = provider
                    .projection_name(&parent.plan, required)
                    .map_err(debug)?
                else {
                    host.world
                        .member_values
                        .insert(slot, Datum::new(Value::Undefined, mark.clone()));
                    host.world
                        .member_unavailable
                        .insert(slot, Datum::new(Value::Bool(false), mark));
                    continue;
                };
                let Some(value) = frame
                    .export_member(
                        &provider,
                        &snap.identity,
                        labels,
                        &name,
                        parent.plan.array_result(required, &provider.plan).as_ref(),
                        &mut counters,
                    )
                    .map_err(debug)?
                else {
                    host.world.member_values.remove(&slot);
                    host.world
                        .member_unavailable
                        .insert(slot, Datum::new(Value::Bool(true), mark));
                    continue;
                };
                host.project(&parent, &key, field, &provider, &value, labels)
                    .map_err(debug)?;
            }
        }
        snap.world = host.world;
        Ok(())
    }
}
