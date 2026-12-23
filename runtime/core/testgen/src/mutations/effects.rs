//! Changes to the declared effects and calls of functions and handlers.

use commonfabric_core_ir::plan::*;
use commonfabric_core_verify::PlanRejection;

use super::{Mutant, Mutation};
use crate::{
    coverage::each_block,
    schema::{BOUND, DONE, ITEMS, MAIN},
};

/// Where an effect summary stands.
#[derive(Clone, Copy)]
enum Owner {
    /// A generated function, whose body has the declared effects.
    Function,
    /// A generated function which declares only the accesses through
    /// references that its body needs.
    Exact,
    /// The generated handler, whose function has them.
    Handler,
}
use Owner::{Exact, Function, Handler};

pub const MUTATIONS: &[Mutation] = &[
    ("a function that omits a relation it reads", |m| {
        omit_required(
            m,
            Exact,
            |e| &mut e.reads.relations,
            |e, &relation| e.reads.queries.is_empty() || relation != ITEMS,
        )?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a handler that omits a relation it reads", |m| {
        omit(m, Handler, |e| &mut e.reads.relations)?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a function that omits a field it reads", |m| {
        omit_required(
            m,
            Exact,
            |e| &mut e.reads.fields,
            |e, field| e.reads.queries.is_empty() || field.field != DONE,
        )?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a handler that omits a field it reads", |m| {
        omit(m, Handler, |e| &mut e.reads.fields)?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a function that omits a query it reads", |m| {
        omit(m, Function, |e| &mut e.reads.queries)?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a handler that omits a query it reads", |m| {
        omit(m, Handler, |e| &mut e.reads.queries)?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a function that omits an input it reads", |m| {
        omit(m, Function, |e| &mut e.reads.inputs)?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a handler that omits an input it reads", |m| {
        omit(m, Handler, |e| &mut e.reads.inputs)?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a function that omits a read through a parameter", |m| {
        omit_parameter(m, Exact, |e| &mut e.reads.through_parameters)?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a handler that omits a read through a parameter", |m| {
        omit_parameter(m, Handler, |e| &mut e.reads.through_parameters)?;
        Some(PlanRejection::UndeclaredRead)
    }),
    ("a function that omits a write through a parameter", |m| {
        omit_parameter(m, Exact, |e| &mut e.writes_through_parameters)?;
        Some(PlanRejection::UndeclaredReferenceWrite)
    }),
    ("a handler that omits a write through a parameter", |m| {
        omit_parameter(m, Handler, |e| &mut e.writes_through_parameters)?;
        Some(PlanRejection::UndeclaredReferenceWrite)
    }),
    ("a function that omits a field it writes", |m| {
        omit(m, Exact, |e| &mut e.writes)?;
        Some(PlanRejection::UndeclaredWrite)
    }),
    ("a handler that omits a field it writes", |m| {
        omit(m, Handler, |e| &mut e.writes)?;
        Some(PlanRejection::UndeclaredWrite)
    }),
    ("a function that omits a relation it creates rows in", |m| {
        omit(m, Function, |e| &mut e.creates)?;
        Some(PlanRejection::UndeclaredCreation)
    }),
    ("a handler that omits a relation it creates rows in", |m| {
        omit(m, Handler, |e| &mut e.creates)?;
        Some(PlanRejection::UndeclaredCreation)
    }),
    ("a function that omits an instance it creates", |m| {
        omit(m, Function, |e| &mut e.creates_instances)?;
        Some(PlanRejection::UndeclaredCreation)
    }),
    ("a handler that omits an instance it creates", |m| {
        omit(m, Handler, |e| &mut e.creates_instances)?;
        Some(PlanRejection::UndeclaredCreation)
    }),
    ("a function that omits a relation it removes from", |m| {
        omit(m, Function, |e| &mut e.removes)?;
        Some(PlanRejection::UndeclaredRemoval)
    }),
    ("a handler that omits a relation it removes from", |m| {
        omit(m, Handler, |e| &mut e.removes)?;
        Some(PlanRejection::UndeclaredRemoval)
    }),
    ("a function that omits an event it sends", |m| {
        omit(m, Function, |e| &mut e.sends)?;
        Some(PlanRejection::UndeclaredSend)
    }),
    ("a handler that omits an event it sends", |m| {
        omit(m, Handler, |e| &mut e.sends)?;
        Some(PlanRejection::UndeclaredSend)
    }),
    ("a function that omits an effect it requests", |m| {
        omit(m, Function, |e| &mut e.effects)?;
        Some(PlanRejection::UndeclaredEffect)
    }),
    ("a handler that omits an effect it requests", |m| {
        omit(m, Handler, |e| &mut e.effects)?;
        Some(PlanRejection::UndeclaredEffect)
    }),
    ("a function that omits a context value it reads", |m| {
        omit(m, Function, |e| &mut e.context)?;
        Some(PlanRejection::UndeclaredContext)
    }),
    ("a handler that omits a context value it reads", |m| {
        omit(m, Handler, |e| &mut e.context)?;
        Some(PlanRejection::UndeclaredContext)
    }),
    ("a function that omits a function it calls", |m| {
        let callers: Vec<_> = m
            .generated()
            .filter(|&id| !m.function(id).calls.is_empty())
            .collect();
        let caller = select(m, &callers)?;
        let calls: Vec<_> = m.function(caller).calls.iter().copied().collect();
        let callee = select(m, &calls)?;
        m.function(caller).calls.remove(&callee);
        Some(PlanRejection::UndeclaredCall(callee))
    }),
    ("a call to a missing function", |m| {
        let missing = FunctionId(m.plan.functions.len() as u32);
        let functions: Vec<_> = m.generated().collect();
        let caller = select(m, &functions)?;
        m.function(caller).calls.insert(missing);
        Some(PlanRejection::UnknownFunction(missing))
    }),
    ("a pure function that declares an effect", |m| {
        let pure: Vec<_> = m
            .generated()
            .filter(|&id| m.function(id).kind == FunctionKind::Pure)
            .collect();
        let id = select(m, &pure)?;
        m.function(id).effects.creates.insert(ITEMS);
        Some(PlanRejection::PureEffects)
    }),
    ("a declared read of a missing relation", |m| {
        let relation = RelationId(99);
        summary(m)?.reads.relations.insert(relation);
        Some(PlanRejection::UnknownRelation(relation))
    }),
    ("a declared write of a missing field", |m| {
        let field = FieldId(99);
        summary(m)?.writes.insert(FieldUse {
            relation: ITEMS,
            field,
        });
        Some(PlanRejection::UnknownField(field))
    }),
    ("a declared read of a missing query", |m| {
        let query = QueryId(99);
        summary(m)?.reads.queries.insert(query);
        Some(PlanRejection::UnknownQuery(query))
    }),
    ("a declared read of a missing input", |m| {
        let input = InputId(99);
        summary(m)?.reads.inputs.insert(input);
        Some(PlanRejection::UnknownInput(input))
    }),
    ("a declared instance of a missing sub-plan", |m| {
        let sub_plan = SubPlanUseId(99);
        summary(m)?.creates_instances.insert(sub_plan);
        Some(PlanRejection::UnknownSubPlan(sub_plan))
    }),
    ("a declared request of a missing effect", |m| {
        let effect = EffectId(99);
        summary(m)?.effects.insert(effect);
        Some(PlanRejection::UnknownEffect(effect))
    }),
    ("a declared event to a missing handler", |m| {
        let handler = HandlerId(99);
        summary(m)?.sends.insert(EventTarget::Handler { handler });
        Some(PlanRejection::UnknownHandler(handler))
    }),
    ("a declared event to a missing verb", |m| {
        let verb = VerbId(99);
        summary(m)?.sends.insert(EventTarget::Member {
            interface: BOUND,
            verb,
        });
        Some(PlanRejection::UnknownVerb(verb))
    }),
    ("a declared read through a missing parameter", |m| {
        let parameter = ParameterId(60);
        summary(m)?
            .reads
            .through_parameters
            .insert(parameter, PlanKeys::new());
        Some(PlanRejection::UnknownParameter(parameter))
    }),
    ("a declared read through the event", |m| {
        summary(m)?
            .reads
            .through_parameters
            .insert(ParameterId(0), PlanKeys::new());
        Some(PlanRejection::InvalidReferenceKind)
    }),
];

fn select<T: Copy>(m: &mut Mutant<'_>, items: &[T]) -> Option<T> {
    (!items.is_empty()).then(|| *m.choices.pick(items))
}

/// Selects the summary of the generated handler or of its function.
fn summary<'a>(m: &'a mut Mutant<'_>) -> Option<&'a mut EffectSummary> {
    let handler = m.plan.handlers.get_mut(&MAIN)?;
    Some(if m.choices.chance(50) {
        &mut handler.effects
    } else {
        &mut m.plan.functions[handler.function.0 as usize].effects
    })
}

/// Tells whether a function with this body declares only the accesses through
/// references that the body needs.
///
/// The generator assumes that a loop can receive a reference from anywhere.
/// The verifier assumes less of a reference that every iteration passes on
/// unchanged. For a probe, the generator declares a read through the row's
/// parameter, as the compiler does, and the verifier does not need it.
fn exact(body: &Block) -> bool {
    let mut exact = true;
    each_block(body, &mut |block| {
        exact &= !block.instructions.iter().any(|instruction| {
            matches!(
                instruction.operation,
                Operation::Loop { .. } | Operation::RowProbe { .. }
            )
        });
    });
    exact
}

/// Lists the summaries of an owner.
fn summaries<'a>(m: &'a mut Mutant<'_>, owner: Owner) -> Vec<&'a mut EffectSummary> {
    match owner {
        Function | Exact => {
            let generated: Vec<_> = m.generated().collect();
            let first = generated[0].0 as usize;
            m.plan.functions[first..first + generated.len()]
                .iter_mut()
                .filter(|function| matches!(owner, Function) || exact(&function.body))
                .map(|function| &mut function.effects)
                .collect()
        }
        Handler => vec![
            &mut m
                .plan
                .handlers
                .get_mut(&MAIN)
                .expect("the generated handler")
                .effects,
        ],
    }
}

/// Removes one entry from one of an owner's declarations.
fn omit<K: Clone + Ord>(
    m: &mut Mutant<'_>,
    owner: Owner,
    entries: fn(&mut EffectSummary) -> &mut PlanKeys<K>,
) -> Option<()> {
    omit_required(m, owner, entries, |_, _| true)
}

/// Removes one entry that `required` admits.
///
/// A function declares a query it reads and need not repeat what the query
/// reads. The generator does repeat it, so a plan without that repetition
/// verifies.
fn omit_required<K: Clone + Ord>(
    m: &mut Mutant<'_>,
    owner: Owner,
    entries: fn(&mut EffectSummary) -> &mut PlanKeys<K>,
    required: fn(&EffectSummary, &K) -> bool,
) -> Option<()> {
    let mut sites = vec![];
    for (index, summary) in summaries(m, owner).into_iter().enumerate() {
        for key in entries(summary).clone() {
            if required(summary, &key) {
                sites.push((index, key));
            }
        }
    }
    let (index, key) = sites.get(m.choices.below(sites.len()))?;
    entries(summaries(m, owner).swap_remove(*index)).remove(key);
    Some(())
}

/// Removes one field from the uses a declaration makes of a parameter.
fn omit_parameter(
    m: &mut Mutant<'_>,
    owner: Owner,
    uses: fn(&mut EffectSummary) -> &mut PlanTable<ParameterId, PlanKeys<FieldId>>,
) -> Option<()> {
    let sites: Vec<_> = summaries(m, owner)
        .into_iter()
        .map(uses)
        .enumerate()
        .flat_map(|(index, uses)| {
            uses.iter()
                .flat_map(|(&parameter, fields)| fields.iter().map(move |&f| (parameter, f)))
                .map(move |(parameter, field)| (index, parameter, field))
                .collect::<Vec<_>>()
        })
        .collect();
    let &(index, parameter, field) = sites.get(m.choices.below(sites.len()))?;
    uses(summaries(m, owner).swap_remove(index))
        .get_mut(&parameter)?
        .remove(&field);
    Some(())
}
