//! Verifies compiler plans and runs query and handler fixtures for Deno tests.

use std::{collections::BTreeMap, io::Read as _};

use commonfabric_core_exec::{cfc::Session, eval::Evaluator, runtime::*};
use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, Label, LabelDictionary, MemoPosition, Recipient, TimedLabel,
    make_principal,
};
use commonfabric_core_verify::{VerifiedPlan, verify_plan};
use serde_json::{Value as Json, json};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let request: Json = serde_json::from_str(&input)?;
    let hex = request["plan"].as_str().unwrap();
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()?;
    let plan = decode_executable(&bytes)?;
    verify_plan(&plan)?;

    let mut labels = LabelDictionary::new();
    if let Some(runs) = request["handlerRuns"].as_array() {
        println!(
            "{}",
            handler_runs(&plan, &request["rows"], runs, &mut labels)?
        );
        return Ok(());
    }

    Err("Expected handler runs".into())
}

include!("../../tests/compiler/handlers.rs");

fn apply(run: &Run, world: &mut World) {
    apply_rows(world, &run.changes, &[]);
}

fn operations(plan: &ExecutablePlan) -> Result<VerifiedPlan<'_>, Box<dyn std::error::Error>> {
    Ok(verify_plan(plan)?)
}

struct Environment<'a> {
    origin: EventOrigin,
    delegate: Option<&'a str>,
    world: &'a World,
    clearance: &'a Clearance,
    identity: &'a SpaceIdentity,
    reader: Option<&'a dyn SnapshotReader>,
    ingress: u64,
    library: &'a VerifiedPlan<'a>,
}

impl Environment<'_> {
    fn session(&self) -> Session {
        let principal = &self.world.context[&ContextValue::Principal];
        let Value::Principal(name) = &*principal.value else {
            unreachable!()
        };
        let Value::Time(time) = *self.world.context[&ContextValue::Time].value else {
            unreachable!()
        };
        Session::authenticated(
            name.clone(),
            principal.label.clone(),
            self.clearance.clone(),
            vec![],
            vec![],
            time,
        )
    }
}

fn bound_world(
    plan: &ExecutablePlan,
    env: &Environment,
) -> Result<World, Box<dyn std::error::Error>> {
    let mut world = env.world.clone();
    let Value::Principal(principal) = &*world.context[&ContextValue::Principal].value else {
        unreachable!()
    };
    let subject = String::from_utf16(&principal.to_utf16())?;
    for (&id, policy) in &plan.policies {
        use commonfabric_core_kernel::IntegrityPattern;
        if let IntegrityExpr::Atom { atom } = &policy.integrity {
            let floor = match atom.kind {
                atom_kind::REPRESENTS_PRINCIPAL => IntegrityPattern::RepresentsPrincipal {
                    subject: subject.clone(),
                },
                atom_kind::AUTHORED_BY => IntegrityPattern::AuthoredBy {
                    sender: Some(subject.clone()),
                    message_id: None,
                },
                atom_kind::AUTHORED_FOR => IntegrityPattern::AuthoredFor {
                    principal: subject.clone(),
                },
                _ => return Err("Unsupported integrity requirement".into()),
            };
            world.integrity.insert(
                id,
                Clearance::new(
                    &make_principal(0, &[]),
                    &[floor],
                    MemoPosition::default(),
                    None,
                ),
            );
        }
    }

    world.partitions = world.rows.keys().map(|key| (key.clone(), vec![])).collect();
    Ok(world)
}
fn interpret_handler(
    plan: &ExecutablePlan,
    handler: HandlerId,
    arguments: Vec<Datum>,
    env: &Environment,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<Run, Box<dyn std::error::Error>> {
    let world = bound_world(plan, env)?;
    let session = env.session();
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let mut evaluator = Evaluator::new(
        env.library,
        &world,
        &session,
        env.identity,
        &bindings,
        &authority,
    );
    evaluator.origin = env.origin;
    evaluator.delegate = env.delegate;
    let run = evaluator
        .trace_handler(handler, arguments, env.ingress, labels, budget)
        .map_err(|e| format!("handler {handler:?}: {e:?}"))?;
    Ok(run)
}

struct QueryRun {
    result: Result<Datum, commonfabric_core_exec::Refusal>,
}

fn interpret_query(
    plan: &ExecutablePlan,
    qid: QueryId,
    arguments: Vec<Datum>,
    env: &Environment,
    labels: &mut LabelDictionary,
    budget: u64,
) -> Result<QueryRun, Box<dyn std::error::Error>> {
    let mut world = bound_world(plan, env)?;
    for param in &plan.queries[&qid].parameters {
        if matches!(plan.types[param.ty.0 as usize], TypeDef::Optional { .. }) {
            let value = world.query_parameters.get_mut(&(qid, param.id)).unwrap();
            if !matches!(*value.value, Value::Some(_) | Value::Undefined) {
                *value = Datum::new(Value::Some(value.clone()), value.label.clone());
            }
        }
    }
    let session = env.session();
    let bindings = BTreeMap::new();
    let authority = BTreeMap::new();
    let mut evaluator = Evaluator::new(
        env.library,
        &world,
        &session,
        env.identity,
        &bindings,
        &authority,
    );
    evaluator.reader = env.reader;
    let result = evaluator
        .query(qid, &arguments, labels, budget, &mut Default::default())
        .map(|output| {
            Datum::new(
                Value::Array(output.rows.into_iter().map(|row| row.record).collect()),
                output.existence,
            )
        });
    Ok(QueryRun { result })
}
