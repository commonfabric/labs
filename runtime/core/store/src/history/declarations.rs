//! Finds the plan whose declarations apply to a stored row.

#![forbid(unsafe_code)]

use std::{
    collections::{BTreeMap, HashMap, hash_map::Entry},
    sync::Arc,
};

use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, PolicyDef},
};

use crate::{
    binding::{PlanDeclarations, RetainedDeclarations, Store},
    labels::{PolicyKey, PolicySet},
    schema::RelationKey,
};

use super::{Error, Result};

/// The owner column of a row, and its user partition or zero.
type Owner = ([u8; 32], u32);

/// LIFE-100. Two versions of a pattern can declare a relation differently, so
/// a row has the declarations of the plan that its own instance runs.
pub(super) struct Declarations {
    retained: Arc<RetainedDeclarations>,
    /// Policies that the space recorded, or that a branch proposes.
    pub overrides: PolicySet,
    found: BTreeMap<(RelationKey, Option<Owner>), usize>,
    /// The plans of a person's own rows, by owner, for each user partition.
    personal: HashMap<u32, HashMap<[u8; 32], PlanHash>>,
}

impl Declarations {
    pub fn load(store: &Store, overrides: PolicySet) -> Result<Self> {
        Ok(Self {
            retained: store.retained_declarations()?,
            overrides,
            found: BTreeMap::new(),
            personal: HashMap::new(),
        })
    }

    /// Selects the plan that declares a row. The owner decides if the retained
    /// plans differ. A row without an instance, such as one of the configured
    /// application, has the declarations of the installed plan.
    pub fn select(
        &mut self,
        store: &Store,
        relation: RelationKey,
        owner: Option<Owner>,
    ) -> Result<usize> {
        if let Some(&place) = self.found.get(&(relation, owner)) {
            return Ok(place);
        }
        let mut place = self.agreed(relation)?;
        if place.is_none()
            && let Some(owner) = owner
            && let Some(plan) = self.owner_plan(store, owner)?
        {
            place = self.declaring(plan, relation)?;
        }
        if place.is_none()
            && let Some(plan) = store.active_plan(relation.lineage)?
        {
            place = self.declaring(plan, relation)?;
        }
        let place = place.ok_or_else(|| self.unknown(relation))?;
        self.found.insert((relation, owner), place);
        Ok(place)
    }

    pub fn plan(&self, place: usize) -> &PlanDeclarations {
        &self.retained.plans[place]
    }

    pub fn policy(&self, place: usize, key: PolicyKey) -> Result<&PolicyDef> {
        self.overrides
            .get(&key)
            .or_else(|| self.plan(place).policies.get(&key.1))
            .ok_or(Error::PolicyUnavailable(key))
    }

    /// Returns each definition that a proposed policy would replace.
    pub fn replaced(&self, key: PolicyKey) -> Result<Vec<&PolicyDef>> {
        if let Some(policy) = self.overrides.get(&key) {
            return Ok(vec![policy]);
        }
        if !self.retained.complete(key.0) {
            return Err(Error::Undecoded(key.0));
        }
        let definitions = (self.retained.plans.iter())
            .filter(|plan| plan.lineage == key.0)
            .filter_map(|plan| plan.policies.get(&key.1))
            .collect::<Vec<_>>();
        if definitions.is_empty() {
            return Err(Error::PolicyUnavailable(key));
        }
        Ok(definitions)
    }

    /// Returns a plan if every retained plan gives a relation the same meaning.
    fn agreed(&self, relation: RelationKey) -> Result<Option<usize>> {
        if !self.retained.complete(relation.lineage) {
            return Ok(None);
        }
        let mut plans =
            (self.retained.plans.iter().enumerate()).filter(|(_, plan)| declares(plan, relation));
        let Some((place, first)) = plans.next() else {
            return Err(self.unknown(relation));
        };
        // The first plan has every policy to which its relation refers.
        let same = plans.all(|(_, plan)| {
            plan.relations[&relation.relation] == first.relations[&relation.relation]
                && first.policies.iter().all(|(&id, policy)| {
                    plan.policies.get(&id).is_none_or(|other| other == policy)
                        || self.overrides.contains_key(&(relation.lineage, id))
                })
        });
        Ok(same.then_some(place))
    }

    fn owner_plan(&mut self, store: &Store, (owner, partition): Owner) -> Result<Option<PlanHash>> {
        if partition == 0 {
            return Ok(store
                .instance_plans(Some(owner))?
                .pop()
                .map(|(_, plan)| plan));
        }
        let plans = match self.personal.entry(partition) {
            Entry::Occupied(plans) => plans.into_mut(),
            Entry::Vacant(entry) => {
                let mut plans = HashMap::new();
                if let Some(person) = store.partition_principal(partition)? {
                    for (instance, plan) in store.instance_plans(None)? {
                        plans.insert(content_hash(&[instance, person].concat()), plan);
                    }
                }
                entry.insert(plans)
            }
        };
        Ok(plans.get(&owner).copied())
    }

    fn declaring(&self, plan: PlanHash, relation: RelationKey) -> Result<Option<usize>> {
        let place = (self.retained.plans.iter()).position(|retained| retained.hash == plan);
        match place {
            Some(place) => Ok(declares(self.plan(place), relation).then_some(place)),
            None if self.retained.complete(relation.lineage) => Ok(None),
            None => Err(Error::Undecoded(relation.lineage)),
        }
    }

    fn unknown(&self, relation: RelationKey) -> Error {
        if self.retained.complete(relation.lineage) {
            Error::AmbiguousPlan(relation)
        } else {
            Error::Undecoded(relation.lineage)
        }
    }
}

fn declares(plan: &PlanDeclarations, relation: RelationKey) -> bool {
    plan.lineage == relation.lineage && plan.relations.contains_key(&relation.relation)
}
