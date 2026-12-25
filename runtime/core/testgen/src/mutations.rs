//! Plans with one mutation each, which the verifier must reject.
//!
//! `base` generates a plan and adds the declarations that a generated
//! handler does not need: a view, its templates, events, a rule, an export
//! and labels. The result verifies. Each entry of `mutations` changes one
//! thing in such a plan and returns the rejection the change must cause.
//!
//! An entry that adds a declaration adds an invalid one to a plan that is
//! otherwise valid. Where an entry has several places to make its change,
//! the choices select one, so each seed tries another place.

mod bodies;
mod declarations;
mod effects;
mod graph;
mod schema;

use std::collections::BTreeSet;

use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::{InstalledPlan, PlanRejection, verify_plan_with_imports};

use crate::{
    choices::Choices,
    handlers::{self, Shape},
    schema::{MAIN, REQUEST, Schema, Types},
};

/// Makes one change. Returns the rejection it must cause, or nothing if the
/// plan has no place for the change.
pub type Change = fn(&mut Mutant<'_>) -> Option<PlanRejection>;

/// A change with the name that a failure reports.
pub type Mutation = (&'static str, Change);

/// A copy of a base plan that a mutation can change.
pub struct Mutant<'a> {
    choices: Choices,
    imported: &'a InstalledPlan,
    types: Types,
    pub plan: ExecutablePlan,
    /// An encoded plan and the hash to install it under. This takes the place
    /// of `plan` when the change is to the encoding or to the hash.
    encoded: Option<(Vec<u8>, PlanHash)>,
}

/// Lists every mutation.
pub fn mutations() -> impl Iterator<Item = &'static Mutation> {
    [
        schema::MUTATIONS,
        graph::MUTATIONS,
        effects::MUTATIONS,
        bodies::MUTATIONS,
    ]
    .into_iter()
    .flatten()
}

/// Generates a verified plan that has a place for every kind of mutation.
pub fn base(choices: &mut Choices, shape: Shape<'_>) -> Schema {
    let mut schema = handlers::handler(choices, shape);
    declarations::declare(&mut schema);
    schema
}

/// Lists the reasons the verifier declares for a rejection.
pub fn reasons() -> BTreeSet<String> {
    include_str!("../../verify/src/plan.rs")
        .split_once("\nrejections! {\n")
        .expect("the declaration of the reasons")
        .1
        .split_once("\n}")
        .expect("the declaration's end")
        .0
        .lines()
        .map(str::trim)
        .filter(|line| !line.starts_with("//"))
        .filter_map(|line| line.split(['(', ',']).next())
        .map(str::to_owned)
        .collect()
}

impl<'a> Mutant<'a> {
    pub fn new(schema: &'a Schema, choices: Choices) -> Self {
        Self {
            choices,
            imported: &schema.imported,
            types: schema.types,
            plan: schema.plan.clone(),
            encoded: None,
        }
    }

    /// Submits the changed plan to the runtime's verifier.
    pub fn verify(&self) -> Result<(), PlanRejection> {
        let imports = [self.imported];
        match &self.encoded {
            Some((bytes, hash)) => {
                InstalledPlan::install_with_imports(bytes, *hash, &imports).map(|_| ())
            }
            None => verify_plan_with_imports(&self.plan, &imports).map(|_| ()),
        }
    }

    /// Selects a key of a table.
    fn key<K: Copy, V>(&mut self, table: impl Fn(&ExecutablePlan) -> &PlanTable<K, V>) -> K {
        let keys: Vec<_> = table(&self.plan).keys().copied().collect();
        *self.choices.pick(&keys)
    }

    /// Adds a type and returns its identifier.
    fn add_type(&mut self, ty: TypeDef) -> TypeId {
        self.plan.types.push(ty);
        TypeId(self.plan.types.len() as u32 - 1)
    }

    /// Lists the functions the generator wrote, which end with the handler's.
    fn generated(&self) -> impl Iterator<Item = FunctionId> + use<> {
        let first = self.plan.effects[&REQUEST].request.0 + 1;
        (first..=self.plan.handlers[&MAIN].function.0).map(FunctionId)
    }

    fn function(&mut self, id: FunctionId) -> &mut Function {
        &mut self.plan.functions[id.0 as usize]
    }
}
