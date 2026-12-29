//! Which rows a person may know of (DATA-15).

use super::*;
use commonfabric_core_exec::World;
use commonfabric_core_kernel::{Clearance, LabelDictionary};
use std::cell::RefCell;

/// The label of a class other than 0, which is public everywhere.
type Classes<'a> = Box<dyn Fn(u32) -> HostResult<Label> + 'a>;
type Restrict<'a> = &'a dyn Fn(&mut World, &mut LabelDictionary) -> Option<()>;

/// Answers for one person at one position of the space. A row can be in the scope
/// of the person and have a label on its existence that they may not read. A
/// reference to it then reads like one to a row that was removed.
pub(crate) struct Knows<'a> {
    plan: &'a ExecutablePlan,
    policy: &'a BrowserPolicy,
    pub principal: PrincipalId,
    classes: Classes<'a>,
    restrict: Option<Restrict<'a>>,
    state: RefCell<Option<State>>,
    /// The answers for each list and each label of a row's existence.
    answers: RefCell<BTreeMap<(RelationId, u32), bool>>,
}

struct State {
    world: World,
    labels: LabelDictionary,
    clearance: Clearance,
}

impl<'a> Knows<'a> {
    pub fn new(
        plan: &'a ExecutablePlan,
        policy: &'a BrowserPolicy,
        principal: PrincipalId,
        labels: &'a LabelStore,
    ) -> Self {
        let classes = Box::new(|id| portable_class(labels, id));
        Self::with_classes(plan, policy, principal, classes)
    }

    pub fn with_classes(
        plan: &'a ExecutablePlan,
        policy: &'a BrowserPolicy,
        principal: PrincipalId,
        classes: Classes<'a>,
    ) -> Self {
        Self {
            plan,
            policy,
            principal,
            classes,
            restrict: None,
            state: Default::default(),
            answers: Default::default(),
        }
    }

    /// Adds the readers that the owner of a lent list has for it.
    pub fn restricted(mut self, restrict: Restrict<'a>) -> Self {
        self.restrict = Some(restrict);
        self
    }

    /// Whether the person may know of a row of `relation` with this label on its
    /// existence. It is the question of `Evaluator::has_row`.
    pub fn row(&self, relation: RelationId, existence: u32) -> HostResult<bool> {
        let declared = &self.plan.relations[&relation].policies;
        if self.restrict.is_none()
            && existence == 0
            && declared.existence.is_none()
            && declared.write_ceiling.is_none()
            && self.policy.access.required.is_empty()
        {
            return Ok(true);
        }
        let key = (relation, existence);
        if let Some(&answer) = self.answers.borrow().get(&key) {
            return Ok(answer);
        }
        let mut state = self.state.borrow_mut();
        if state.is_none() {
            *state = Some(self.state()?);
        }
        let State {
            world,
            labels,
            clearance,
        } = state.as_mut().expect("resolved policies");
        let label = match existence {
            0 => labels.public(),
            id => labels.intern((self.classes)(id)?)?,
        };
        let answer = checked(cfc::knows_row(world, relation, &label, clearance, labels))?;
        self.answers.borrow_mut().insert(key, answer);
        Ok(answer)
    }

    fn state(&self) -> HostResult<State> {
        let mut labels = LabelDictionary::new();
        labels.advance_positions(self.policy.position)?;
        let mut classes = BTreeMap::from([(0, labels.public())]);
        for &id in self.policy.bindings.values().filter(|&&id| id != 0) {
            classes.insert(id, labels.intern((self.classes)(id)?)?);
        }
        let mut world = World::default();
        checked(cfc::resolve(
            self.plan,
            self.policy,
            &classes,
            &mut labels,
            &mut world,
        ))?;
        if let Some(restrict) = self.restrict {
            restrict(&mut world, &mut labels).ok_or("Invalid readers")?;
        }
        let session = BrowserSession {
            id: vec![],
            principal: subject(self.principal),
        };
        let (session, _) = checked(self.policy.session(&session, 0, &labels))?;
        Ok(State {
            clearance: session.clearance().clone(),
            world,
            labels,
        })
    }
}
