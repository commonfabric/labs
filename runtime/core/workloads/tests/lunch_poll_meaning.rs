//! Runs all seven M3.1 contracts against the reference and deliberately broken subjects.

#![cfg(not(target_arch = "wasm32"))]

#[path = "../lunch_poll/tests/plan.rs"]
mod plan;
mod support;

mod reference {
    use commonfabric_core_reference::plan_exec as engine;
    include!("../lunch_poll/tests/reference.rs");
    fn run(
        machine: &mut Interpreter,
        handler: HandlerId,
        arguments: Vec<Datum>,
        ingress: u64,
    ) -> Result<Run, SubjectError> {
        let environment = engine::Environment {
            delegate: None,
            origin: Default::default(),
            world: &machine.world,
            clearance: &machine.clearance,
            reader: None,
            library: &BTreeMap::new(),
            identity: &identity(),
            ingress,
        };
        engine::interpret_handler(
            machine.plan,
            handler,
            arguments,
            &environment,
            &mut machine.labels,
            BUDGET,
        )
        .map_err(backend)
    }
}

mod direct {
    pub mod wire {
        include!("../lunch_poll/tests/wire.rs");
    }
    use commonfabric_core_exec::runtime as engine;
    include!("../lunch_poll/tests/reference.rs");
    fn run(
        machine: &mut Interpreter,
        handler: HandlerId,
        arguments: Vec<Datum>,
        ingress: u64,
    ) -> Result<Run, SubjectError> {
        let verified = commonfabric_core_verify::verify_plan(machine.plan).map_err(backend)?;
        let Value::Principal(principal) = &*machine.world.context[&ContextValue::Principal].value
        else {
            unreachable!()
        };
        let time = match machine.world.context.get(&ContextValue::Time) {
            Some(time) => match *time.value {
                Value::Time(seconds) => seconds,
                _ => unreachable!(),
            },
            // A view runs outside of any event.
            None => 0,
        };
        let session = commonfabric_core_exec::cfc::Session::authenticated(
            principal.clone(),
            machine.labels.public(),
            machine.clearance.clone(),
            vec![],
            vec![],
            time,
        );
        commonfabric_core_exec::eval::Evaluator::new(
            &verified,
            &machine.world,
            &session,
            &identity(),
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .trace_handler(handler, arguments, ingress, &mut machine.labels, BUDGET)
        .map_err(backend)
    }
}

mod reference_checks {
    use super::reference::ReferenceSubject as Subject;
    include!("../lunch_poll/tests/contracts.rs");
}
mod exec_checks {
    use super::direct::ReferenceSubject as Subject;
    include!("../lunch_poll/tests/contracts.rs");
}
mod websocket_checks {
    use super::direct::wire::Subject;
    include!("../lunch_poll/tests/contracts.rs");
}
