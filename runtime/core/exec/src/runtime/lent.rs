//! The rules for a write to a list that another instance lends.

use std::{cell::RefCell, rc::Rc, sync::Arc};

use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel::{LabelDictionary, TimedLabel};
use commonfabric_core_verify::InstalledPlan;

use super::World;
use crate::{Refusal, client::BrowserPolicy};

/// A list that another instance owns and lends to the one that runs a handler.
///
/// A write to the list has to meet what its owner requires (LABEL-47). The plan of
/// the recipient does not say that: it numbers its policies for itself, and it can be
/// older than the plan that the owner runs.
#[derive(Clone)]
pub struct Lent {
    plan: Arc<InstalledPlan>,
    owner: Option<Text>,
    rules: Rc<World>,
    refused: Rc<RefCell<Option<Unmet>>>,
}

/// The requirement of the owner that a write did not meet. It is for the log of the
/// server and not for the person who wrote.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unmet {
    /// The field, or none for the membership of the list.
    pub field: Option<FieldId>,
    pub what: Requirement,
}

/// What a write to a lent list lacked.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Requirement {
    /// The owner names the handlers that may write, and this is another one.
    Writer(Option<HandlerId>),
    /// Any other rule of the owner about who writes, or what.
    Rule,
    /// The owner requires a field that the recipient does not know, and declares no
    /// default for it.
    Value,
}

impl Lent {
    /// Resolves the rules of the owner for the person who writes. `policy` holds the
    /// owner's own roles, and `owner` is the person who created its instance. The owner
    /// has to hold every field of the list that the recipient declares in `known`.
    pub fn new(
        (relation, known): (RelationId, &RelationDef),
        (plan, owner): (Arc<InstalledPlan>, Option<Text>),
        policy: &BrowserPolicy,
        classes: &PlanTable<u32, TimedLabel>,
        labels: &mut LabelDictionary,
    ) -> Result<Self, Refusal> {
        let declared = plan.verified().executable().relations.get(&relation);
        let holds = |id| declared.is_some_and(|relation| relation.fields.contains_key(id));
        if !known.fields.keys().all(holds) {
            return Err(Refusal::Missing);
        }
        let mut rules = World::default();
        crate::cfc::resolve(
            plan.verified().executable(),
            policy,
            classes,
            labels,
            &mut rules,
        )?;
        Ok(Self {
            plan,
            owner,
            rules: Rc::new(rules),
            refused: Default::default(),
        })
    }

    /// The plan of the instance that owns the list.
    pub fn plan(&self) -> &ExecutablePlan {
        self.plan.verified().executable()
    }

    /// The person who created the instance that owns the list. A list that only its
    /// owner may write means that person, and not who created the recipient.
    pub(super) fn owner(&self) -> Option<&Text> {
        self.owner.as_ref()
    }

    /// The policies of the owner, resolved for the person who writes. It has no rows.
    pub(super) fn rules(&self) -> &World {
        &self.rules
    }

    /// Whether a write policy of the owner can name a handler of `plan`. A policy
    /// names a handler by the plan that holds it, and by its identifier (LABEL-103).
    pub(super) fn names(&self, plan: PlanHash) -> bool {
        self.plan.verified().hash() == plan
    }

    /// Keeps the first requirement that a write did not meet.
    pub(super) fn refuse(&self, field: Option<FieldId>, what: Requirement) {
        self.refused
            .borrow_mut()
            .get_or_insert(Unmet { field, what });
    }

    /// Takes the requirement that a write of the last run did not meet.
    pub fn take_unmet(&self) -> Option<Unmet> {
        self.refused.take()
    }

    /// The fields of the list that a recipient with this declaration does not know.
    pub fn unknown<'a>(
        &'a self,
        relation: RelationId,
        known: &'a RelationDef,
    ) -> impl Iterator<Item = (FieldId, &'a FieldDef)> {
        let fields = self.plan().relations.get(&relation);
        fields
            .into_iter()
            .flat_map(|relation| &relation.fields)
            .filter(|(id, _)| !known.fields.contains_key(id))
            .map(|(id, field)| (*id, field))
    }
}
