//! Links handler-created instances to their verified provider and projects
//! committed child exports under the current test actor's clearance.

use super::*;
use commonfabric_core_exec::{
    Reference, VerifiedPlan,
    cfc::Creator,
    runtime::{Change, Destination, Staged},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_server::{
    directory::Child,
    exec_core::{
        composition::{Declaration, Lock, ReferenceSite, State},
        first_values::{Fields, Refused},
    },
};
use commonfabric_core_store::labels::LabelStore;
use std::rc::Rc;

/// Why a handler could not create an instance.
pub(super) enum Uncreated {
    /// It gives a field a value that the field does not take from it.
    Value(Refused),
    Other,
}

impl From<String> for Uncreated {
    fn from(_: String) -> Self {
        Self::Other
    }
}

impl From<&str> for Uncreated {
    fn from(_: &str) -> Self {
        Self::Other
    }
}

pub(super) struct Created {
    provider: usize,
    state: State,
}

pub(super) struct Children {
    imports: Vec<Rc<InstalledPlan>>,
    lock: Lock,
    committed: Map<Id, Created>,
}

impl Children {
    pub(super) fn new(source: &Pattern, imports: Vec<InstalledPlan>) -> Result<Self> {
        let lock = Lock::parse(std::str::from_utf8(&source.lock).map_err(debug)?).map_err(debug)?;
        Ok(Self {
            imports: imports.into_iter().map(Rc::new).collect(),
            lock,
            committed: Map::new(),
        })
    }

    pub(super) fn is_empty(&self) -> bool {
        self.committed.is_empty()
    }

    /// Whether the new instance's plan has a rule that sends events.
    pub(super) fn sends_events(&self, child: &Created) -> bool {
        let plan = self.imports[child.provider].verified();
        let mut rules = plan.rules.values();
        rules.any(|rule| matches!(rule.principal, RulePrincipal::Writer { .. }))
    }

    pub(super) fn insert(&mut self, child: Created) {
        self.committed.insert(child.state.id, child);
    }
}

impl Instance<'_> {
    /// Returns the name and the plan of a pattern that this one applies or
    /// creates.
    pub(super) fn linked(&self, hash: PlanHash) -> Option<(String, VerifiedPlan<'_>)> {
        let mut imports = self.children.imports.iter();
        let place = imports.position(|plan| plan.verified().hash() == hash)?;
        let root = &self.source.plans[place].root;
        // A default export has no name of its own.
        let name = match root.rsplit_once('#') {
            Some((module, "default")) => module,
            Some((_, name)) => name,
            None => root,
        };
        Some((name.into(), self.children.imports[place].verified()))
    }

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
        entry: &mut Staged,
        world: &World,
        creator: Creator<'_>,
        labels: &mut LabelDictionary,
        store: &mut Store,
    ) -> Result<(Child, Created), Uncreated> {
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
        // The same check as the server's, before the labels get their numbers.
        let declaration = self.declaration(provider)?;
        let fields = Fields::new(declaration.plan.executable(), declaration.lock);
        fields
            .ok_or("missing child inputs")?
            .creation(entry, Some(creator), "", Some, labels)
            .map_err(Uncreated::Value)?;
        let entry = &*entry;
        let mut classes = LabelStore::open(store).map_err(debug)?;
        // The new instance can keep a label that the space has not stored yet,
        // such as the author of a text that a person just typed.
        if let Change::CreateInstance { target, .. } = &entry.change
            && let Value::Reference(Reference::Pattern { bindings, .. }) = &*target.value
        {
            for argument in bindings.values() {
                let label = labels.resolve(&argument.label).map_err(debug)?;
                if labels.is_public(&argument.label) && classes.find_class(label).is_none() {
                    classes
                        .write(store, |tx| tx.intern_class_shape(label))
                        .map_err(debug)?;
                }
            }
        }
        let (pending, state) = Child::linked(
            &parent,
            &self.declaration(provider)?,
            self.id,
            entry,
            world,
            &store.space_identity().map_err(debug)?,
            labels,
            |label| classes.find_class(labels.resolve(label).ok()?),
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
        let role = policy.viewer_role.ok_or("missing role")?;
        let parent = self.declaration(self.children.imports.len())?;
        let mut edges = vec![];
        for (key, row) in &snap.world.rows {
            for (&field, value) in &row.fields {
                let ty = parent.plan.relations[&key.relation].fields[&field].ty.ty;
                if let TypeDef::Reference {
                    kind: RefKind::Instance { interface },
                } = parent.plan.types[ty.0 as usize]
                    && let Value::Reference(Reference::Handle(id)) = *value.value
                    && let Some(child) = self.children.committed.get(&id)
                {
                    edges.push((interface, child));
                }
            }
        }
        for (interface, child) in edges {
            let provider = self.declaration(child.provider)?;
            let frame = child
                .state
                .clone()
                .with_lent_rows(&snap.world)
                .snapshot_for(&provider, actor, policy, labels)
                .map_err(debug)?;
            let site = ReferenceSite {
                selected: None,
                handle: child.state.id,
                interface,
                role,
                audience: labels.public(),
                path: Default::default(),
            };
            frame
                .project_reference(
                    &parent.plan,
                    site,
                    &provider,
                    || self.children.imports[child.provider].clone(),
                    &snap.identity,
                    labels,
                    None,
                    &mut snap.world,
                    &snap.session,
                )
                .map_err(debug)?;
        }
        Ok(())
    }
}
