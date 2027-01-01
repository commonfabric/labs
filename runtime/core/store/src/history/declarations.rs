//! Finds the plan whose declarations apply to a stored row.

#![forbid(unsafe_code)]

use std::{
    collections::{BTreeMap, HashMap, hash_map::Entry},
    sync::Arc,
};

use commonfabric_core_ir::{
    bundle::content_hash,
    plan::{PlanHash, PolicyDef, PolicyId, RelationDef, SearchIndexId},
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
    /// People whose first own rows can be on a branch, so that the main line
    /// does not name the person of their partition.
    pub people: Vec<[u8; 32]>,
    found: BTreeMap<(RelationKey, Option<Owner>), usize>,
    /// The plans of a person's own rows, by owner, for each user partition.
    personal: HashMap<u32, HashMap<[u8; 32], PlanHash>>,
}

impl Declarations {
    pub fn load(store: &Store, overrides: PolicySet) -> Result<Self> {
        Ok(Self {
            retained: store.retained_declarations()?,
            overrides,
            people: vec![],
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
            place = self.declaring(plan, relation);
        }
        if place.is_none()
            && let Some(plan) = store.active_plan(relation.lineage)?
        {
            place = self.declaring(plan, relation);
        }
        let place = place.ok_or_else(|| self.unknown(relation))?;
        self.found.insert((relation, owner), place);
        Ok(place)
    }

    /// Returns `place`, or the plan of another version if the one at `place`
    /// lacks a part of the relation. A row also has the columns and indexes
    /// that other versions of its pattern added.
    pub fn having(
        &self,
        store: &Store,
        place: usize,
        relation: RelationKey,
        part: impl Fn(&RelationDef) -> bool,
    ) -> Result<usize> {
        let has = |&place: &usize| {
            let plan = self.plan(place);
            declares(plan, relation) && part(&plan.relations[&relation.relation])
        };
        if has(&place) {
            return Ok(place);
        }
        let installed = self.installed(store, relation)?;
        let mut others = installed.into_iter().chain(0..self.retained.plans.len());
        Ok(others.find(has).unwrap_or(place))
    }

    /// Returns the plan that says by which columns the table orders an index.
    /// That is the installed version. Another version can give the index's
    /// number to other columns, and then the entry of a row would get their
    /// label.
    pub fn ordering(
        &self,
        store: &Store,
        place: usize,
        relation: RelationKey,
        index: SearchIndexId,
    ) -> Result<usize> {
        let place = self.installed(store, relation)?.unwrap_or(place);
        self.having(store, place, relation, |def| {
            def.indexes.contains_key(&index)
        })
    }

    fn installed(&self, store: &Store, relation: RelationKey) -> Result<Option<usize>> {
        let Some(root) = store.active_plan(relation.lineage)? else {
            return Ok(None);
        };
        // A pattern that the installed one creates can have lists of its own.
        // Its instances can keep such a table from following it (LIFE-15).
        let mut found = self.declaring(root, relation);
        let mut plans = vec![root];
        let mut next = 0;
        while found.is_none()
            && let Some(&hash) = plans.get(next)
        {
            next += 1;
            let Some(plan) = self.retained.plans.iter().find(|plan| plan.hash == hash) else {
                continue;
            };
            for &link in &plan.links {
                if plans.contains(&link) {
                    continue;
                }
                plans.push(link);
                if let Some(place) = self.declaring(link, relation) {
                    let def = &self.plan(place).relations[&relation.relation];
                    if store.read(|s| Ok(s.follows(relation, def)))? {
                        found = Some(place);
                        break;
                    }
                }
            }
        }
        Ok(found)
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
        let def = &first.relations[&relation.relation];
        let same = plans.all(|(_, plan)| {
            plan.relations[&relation.relation] == *def
                && policies(def).all(|id| {
                    plan.policies.get(&id) == first.policies.get(&id)
                        || self.overrides.contains_key(&(relation.lineage, id))
                })
        });
        Ok(same.then_some(place))
    }

    fn owner_plan(&mut self, store: &Store, (owner, partition): Owner) -> Result<Option<PlanHash>> {
        // A private request of a person has the instance itself as its owner.
        let shared = store.instance_plans(Some(owner))?.pop();
        if shared.is_some() || partition == 0 {
            return Ok(shared.map(|(_, plan)| plan));
        }
        let plans = match self.personal.entry(partition) {
            Entry::Occupied(plans) => plans.into_mut(),
            Entry::Vacant(entry) => {
                let person = store.partition_principal(partition)?;
                let people = person.map_or_else(|| self.people.clone(), |person| vec![person]);
                let mut plans = HashMap::new();
                for (instance, plan) in store.instance_plans(None)? {
                    for person in &people {
                        plans.insert(content_hash(&[instance, *person].concat()), plan);
                    }
                }
                entry.insert(plans)
            }
        };
        Ok(plans.get(&owner).copied())
    }

    /// Returns nothing for a plan that this build does not decode. A row of
    /// its instance has the declarations of the installed plan, if there are
    /// any.
    fn declaring(&self, plan: PlanHash, relation: RelationKey) -> Option<usize> {
        let place = (self.retained.plans.iter()).position(|retained| retained.hash == plan)?;
        declares(self.plan(place), relation).then_some(place)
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

/// The policies that decide the labels and requirements of a relation.
fn policies(def: &RelationDef) -> impl Iterator<Item = PolicyId> {
    let rows = &def.policies;
    let rows = [rows.declared_floor, rows.existence, rows.write_ceiling];
    let fields = (def.fields.values()).flat_map(|field| {
        [
            field.floor,
            field.write_ceiling,
            field.ty.requires_integrity,
        ]
    });
    rows.into_iter().chain(fields).flatten()
}
