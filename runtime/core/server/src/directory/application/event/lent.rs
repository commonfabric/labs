//! Writes to a list that another instance owns.

use super::*;
use crate::directory::application::inputs;
use commonfabric_core_exec::{
    World,
    client::BrowserPolicy,
    runtime::{Lent, Requirement},
};
use commonfabric_core_ir::identity::Id;
use commonfabric_core_kernel::LabelDictionary;

/// The lists that an instance reads from others, with the instance that owns each.
pub(in crate::directory::application) type Borrowed = BTreeMap<RelationId, [u8; 32]>;

/// The instance that owns a lent list, with the plan that it runs.
pub(super) struct Lender {
    pub instance: [u8; 32],
    pub installed: InstancePlan,
    pub configured: bool,
}

/// The owner of each lent list, or why this event cannot write to the list.
pub(super) type Lenders = BTreeMap<RelationId, Result<Lender, Unprepared>>;

/// Whether a handler can write to one of these lists. A row that it gets as an
/// argument can be of any of them.
pub(in crate::directory) fn writes(handler: &HandlerDef, lists: &[RelationId]) -> bool {
    let effects = &handler.effects;
    let named = |relation: &RelationId| lists.contains(relation);
    !lists.is_empty()
        && (!effects.writes_through_parameters.is_empty()
            || effects.creates.iter().any(named)
            || effects.removes.iter().any(named)
            || effects.writes.iter().any(|field| named(&field.relation)))
}

/// The owners of the lists that the event changes, once for each.
pub(super) fn written(lenders: Lenders, overlay: &EventOverlay) -> Vec<([u8; 32], InstancePlan)> {
    let upserts = overlay.upserts.iter().map(|(key, _)| key.relation);
    let deletes = overlay.deletes.iter().map(|(key, _)| key.relation);
    let relations = upserts
        .chain(deletes)
        .chain(
            overlay
                .personal_columns
                .iter()
                .map(|((key, _), _)| key.relation),
        )
        .collect::<std::collections::BTreeSet<_>>();
    let mut owners = BTreeMap::new();
    for (relation, lender) in lenders {
        if let Ok(lender) = lender
            && relations.contains(&relation)
        {
            owners.insert(lender.instance, lender.installed);
        }
    }
    owners.into_iter().collect()
}

impl Execution<'_> {
    /// Gives a run what the owners of the lists that the handler can write require of a
    /// write (LABEL-47).
    pub(super) fn lend(
        &self,
        actor: PrincipalId,
        handler: (&ExecutablePlan, HandlerId),
        borrowed: &Borrowed,
        policy: &BrowserPolicy,
        world: &mut World,
        labels: &mut LabelDictionary,
    ) -> Lenders {
        let (plan, handler) = handler;
        let Some(handler) = plan.handlers.get(&handler) else {
            return Lenders::new();
        };
        borrowed
            .iter()
            .filter(|&(&relation, _)| writes(handler, &[relation]))
            .map(|(&relation, &instance)| {
                let known = (relation, &plan.relations[&relation]);
                let lender = self
                    .lender(
                        actor,
                        instance,
                        (plan.header.lineage, known),
                        policy,
                        labels,
                    )
                    .map(|(lent, lender)| {
                        world.lent.insert(relation, lent);
                        lender
                    });
                (relation, lender)
            })
            .collect()
    }

    fn lender(
        &self,
        actor: PrincipalId,
        instance: [u8; 32],
        (lineage, known): (LineageId, (RelationId, &RelationDef)),
        policy: &BrowserPolicy,
        labels: &mut LabelDictionary,
    ) -> Result<(Lent, Lender), Unprepared> {
        let store = self
            .core
            .ok_or_else(|| Unprepared::fault("lender store"))?
            .store();
        let plans = &self.application.plans;
        let id = Id::from_bytes(instance);
        let mut reader = self.reader.borrow_mut();
        let row = reader
            .read(|s| s.instance(id))
            .map_err(Unprepared::fault)?
            .ok_or(ReasonClass::NotFound)?;
        let Delayed::Ready(installed) =
            installed_plan(&mut reader, store, plans, id, row.plan, || {
                following::plan_lock(store, row.plan)
            })
            .map_err(Unprepared::fault)?
        else {
            return Err(ReasonClass::Unavailable.into());
        };
        let plan = &installed.plan;
        if plan.header.lineage != lineage {
            // Another program numbers its lists for itself.
            return Err(ReasonClass::Invalid.into());
        }
        // The person can be new to this instance. Only this event uses the classes
        // that are missing for them.
        let mut classes = reader
            .read(|s| Ok(LabelStore::load(s)))
            .map_err(Unprepared::fault)?
            .map_err(Unprepared::fault)?;
        let configured =
            crate::exec_core::install::is_configured(store, plan.header.lineage, instance)
                .map_err(Unprepared::fault)?;
        let roles = if configured {
            BTreeMap::new()
        } else {
            let policies = plan.policies.values().collect::<Vec<_>>();
            reader
                .read(|s| {
                    let bindings = s.authenticated_bindings(row)?;
                    let lenders = inputs::lenders(plan, &bindings);
                    let lock = inputs::role_lock(plan, installed.lock.as_deref());
                    let present =
                        inputs::Present::stored(s, plan, lock.as_ref(), id, &bindings, &lenders)?;
                    let plan = |hash| {
                        let bytes = following::executable_bytes(s, hash)?;
                        Ok(bytes.and_then(|b| plans.declared_in_snapshot(hash, &b)))
                    };
                    inputs::policy_roles(
                        s,
                        &mut classes,
                        &policies,
                        &bindings,
                        &present,
                        plan,
                        |_| {},
                    )
                })
                .map(inputs::people)
                .map_err(Unprepared::fault)?
        };
        let person = did(&actor.0);
        for definition in plan.policies.values() {
            let shape = crate::exec_core::audience(definition, &person, &roles)
                .map_err(Unprepared::fault)?;
            let shape = shape.try_into().map_err(Unprepared::fault)?;
            classes.stage_class(&shape).map_err(Unprepared::fault)?;
        }
        let mut policy = BrowserPolicy {
            instance,
            bindings: Default::default(),
            floors: Default::default(),
            inputs: Default::default(),
            ..policy.clone()
        };
        inputs::bind_roster(plan, &roles, &mut policy, &classes, actor)
            .ok_or_else(|| Unprepared::fault("lender roster"))?;
        let mut resolved = PlanTable::new();
        for &class in policy.bindings.values() {
            let label = crate::exec_core::cursor::resolved_class(&classes, class)
                .and_then(crate::directory::application::bindings::portable)
                .ok_or_else(|| Unprepared::fault("lender label"))?;
            let label = labels.intern(label).map_err(Unprepared::fault)?;
            resolved.insert(class, label);
        }
        let creator = self.core.and_then(|core| core.instance_creator(id));
        let owner = creator.map(|creator| did(&creator.0).as_str().into());
        let lent = Lent::new(
            known,
            (plan.installed.clone(), owner),
            &policy,
            &resolved,
            labels,
        )?;
        let lender = Lender {
            instance,
            installed: *installed,
            configured,
        };
        Ok((lent, lender))
    }

    /// Writes to the log which requirement of its owner a refused write to a list did
    /// not meet, once for each (LABEL-50).
    pub(super) fn report_unmet(&self, world: &World, lenders: &Lenders) {
        for (&relation, lender) in lenders {
            let Ok(lender) = lender else { continue };
            let Some(unmet) = world.lent.get(&relation).and_then(Lent::take_unmet) else {
                continue;
            };
            let owner = (lender.instance, &lender.installed);
            let what = Lack::Unmet(unmet.what);
            self.report_refused(owner, (relation, unmet.field), what);
        }
    }

    /// Writes once to the log why an instance refused a write to this place, or cannot
    /// show it.
    pub(in crate::directory::application) fn report_refused(
        &self,
        (instance, installed): ([u8; 32], &InstancePlan),
        (relation, field): (RelationId, Option<FieldId>),
        what: Lack,
    ) {
        let key = (instance, relation, field, what);
        if self.application.unmet.borrow_mut().insert(key) {
            let refused = refused_write(instance, installed, relation, field, what);
            crate::auth::log_error("lent list", refused);
        }
    }
}

/// Why a write was refused, or a list is not available.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub(in crate::directory) enum Lack {
    /// The owner of a lent list requires this of a write.
    Unmet(Requirement),
    /// The instance that runs the handler cannot write there.
    Own(&'static str),
    /// The instance cannot read the list that another one lends to it.
    Unread(&'static str),
}

/// Names the instance, the place and the requirement, as its source names them.
fn refused_write(
    instance: [u8; 32],
    installed: &InstancePlan,
    relation: RelationId,
    field: Option<FieldId>,
    what: Lack,
) -> String {
    let lock = installed.lock.as_deref().and_then(|lock| {
        commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(lock).ok()?).ok()
    });
    let list = lock
        .as_ref()
        .and_then(|lock| {
            lock.relations
                .active
                .iter()
                .find(|(_, id)| **id == relation.0)
        })
        .map_or_else(|| format!("list {}", relation.0), |(name, _)| name.clone());
    let place = match field {
        None => list,
        Some(field) => {
            let name = lock.as_ref().and_then(|lock| {
                let fields = lock.fields.get(&relation.0)?;
                fields.active.iter().find(|(_, id)| **id == field.0)
            });
            let name = name.map_or_else(|| field.0.to_string(), |(name, _)| name.clone());
            format!("{list}.{name}")
        }
    };
    let what = match what {
        Lack::Unmet(what) => what,
        Lack::Own(missing) => {
            return format!(
                "Instance {} refused its own write to {place}: {missing}.",
                crate::auth::hex(&instance)
            );
        }
        Lack::Unread(missing) => {
            return format!(
                "Instance {} cannot show {place} of another instance: {missing}.",
                crate::auth::hex(&instance)
            );
        }
    };
    let missing = match what {
        Requirement::Writer(Some(handler)) => {
            let name = lock.as_ref().and_then(|lock| {
                let handlers = &lock.handlers.active;
                handlers.iter().find(|(_, id)| **id == handler.0)
            });
            let name = name.map_or_else(|| handler.0.to_string(), |(name, _)| name.clone());
            format!("only its handler {name} may write there")
        }
        Requirement::Writer(None) => "it names who may write there".into(),
        Requirement::Rule => "the value or its writer does not meet the rule there".into(),
    };
    format!(
        "Instance {} refused a write of another instance to {place}: {missing}.",
        crate::auth::hex(&instance)
    )
}
