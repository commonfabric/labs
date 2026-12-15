//! Durability: what is durable before what, and a run that goes on from its
//! log after its process ended (module 26, "Durability").

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::sync::{Arc, Mutex};

use harness_loop::TurnStart;
use harness_records::{
    Class, Disposition, Event, EventBody, EventKind, Label, MessageSource, Owed, PromptRole,
    RunOutcome, RunStatus, SessionId, SessionStatus, ToolEffect, TrustKind,
};
use harness_store::Store;
use serde_json::json;
use support::*;

/// The tool `send`, which changes something outside the session.
fn send(repeatable_for_ms: Option<u64>, stall: bool) -> KitTool {
    let mut send = descriptor("send", ToolEffect::Change);
    send.repeatable_for_ms = repeatable_for_ms;
    let run: Run = Arc::new(|_| Ok(outcome("sent", Some(Label::default())).into()));
    KitTool {
        descriptor: send,
        label: Some(Label::default()),
        behavior: if stall {
            Behavior::StallOnce(run)
        } else {
            Behavior::Return(run)
        },
    }
}

/// What was observed, and the kinds of the events that were durable then.
type Observed = (String, Vec<EventKind>);

fn kinds(events: &[Event]) -> Vec<EventKind> {
    events.iter().map(|event| event.body.kind()).collect()
}

/// A world with the tool `tool`, and a session in it with a turn started.
/// The store's writer stops as a killed process does once it has written
/// `halt_after_events` events: those events are durable, and the process
/// does nothing after them. The model calls the tool once and then stops,
/// whichever process asks it.
async fn started(tool: KitTool, halt_after_events: Option<u64>) -> (World, SessionId) {
    let name = tool.descriptor.name.to_string();
    let mut world = World::new(profile(), vec![tool]);
    if halt_after_events.is_some() {
        world.restart(halt_after_events);
    }
    let script = world.script.clone();
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
        if shown_outcomes(&seen.context).is_empty() {
            script.push([calls(&[(&name, json!({}))])]);
        } else {
            script.push([says("done")]);
        }
    }));
    let session = world.open("one").await;
    let start = TurnStart {
        parts: vec![command("send it")],
        ..TurnStart::default()
    };
    let started = world.harness.start(&session, start).await;
    // A kill at the turn's first event leaves the turn durable and its
    // caller untold.
    assert_eq!(started.is_err(), halt_after_events == Some(2));
    (world, session)
}

/// Opens the store again as a new process does, and carries the session's
/// run to its terminal state.
async fn resume(world: &mut World, session: &SessionId) -> RunOutcome {
    world.restart(None);
    // The log holds no partial event.
    world.store.verify(session).unwrap();
    let in_flight: Vec<SessionId> = world
        .store
        .sessions_in_flight()
        .unwrap()
        .into_iter()
        .map(|listed| listed.id)
        .collect();
    assert_eq!(in_flight, std::slice::from_ref(session));
    assert_eq!(
        world.harness.restore(session, None).await.unwrap(),
        SessionStatus::Open
    );
    world.harness.drive(session).await.unwrap().outcome
}

/// The events of the turn that no kill interrupts.
const WHOLE: [EventKind; 10] = [
    EventKind::SessionOpened,
    EventKind::TurnStarted,
    EventKind::ModelAttempt,
    EventKind::ModelMessage,
    EventKind::Decision,
    EventKind::Decision,
    EventKind::ToolCallOutcome,
    EventKind::ModelAttempt,
    EventKind::ModelMessage,
    EventKind::RunCompleted,
];

#[tokio::test]
async fn t_agent_12_the_turn_no_kill_interrupts_records_these_events() {
    let (world, session) = started(send(Some(60_000), false), None).await;

    world.harness.drive(&session).await.unwrap();

    assert_eq!(kinds(&world.events(&session)), WHOLE);
}

#[tokio::test]
async fn t_agent_12_a_kill_after_the_response_is_durable_starts_its_call_once() {
    // The writer stops at the response: no call of it has started.
    let (mut world, session) = started(send(Some(60_000), false), Some(4)).await;
    let killed = world.harness.drive(&session).await;
    assert_eq!(killed.unwrap_err().class.as_str(), "store");
    assert_eq!(kinds(&world.events(&session)), WHOLE[..4]);
    assert!(world.kit.received.lock().unwrap().is_empty());

    let outcome = resume(&mut world, &session).await;

    assert!(matches!(outcome, RunOutcome::Completed { .. }));
    // The provider was asked for the outcome by the call's identifier, held
    // none, and was sent the call.
    let call = world.outcomes(&session)[0].record.call.clone();
    assert_eq!(
        *world.kit.outcome_asked.lock().unwrap(),
        std::slice::from_ref(&call)
    );
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert_eq!(kinds(&world.events(&session)), WHOLE);
}

#[tokio::test]
async fn t_agent_12_a_call_that_took_effect_before_a_kill_is_not_sent_again() {
    // The writer stops after the response: the call reaches its tool, and
    // its outcome is never durable.
    let (mut world, session) = started(send(Some(60_000), false), Some(5)).await;
    world.harness.drive(&session).await.unwrap_err();
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert_eq!(kinds(&world.events(&session)), WHOLE[..4]);

    let outcome = resume(&mut world, &session).await;

    assert!(matches!(outcome, RunOutcome::Completed { .. }));
    // The provider held the outcome under the call's identifier, so the
    // call took effect once.
    let call = world.outcomes(&session)[0].record.call.clone();
    assert_eq!(
        *world.kit.outcome_asked.lock().unwrap(),
        std::slice::from_ref(&call)
    );
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert_eq!(kinds(&world.events(&session)), WHOLE);
    assert_eq!(
        shown_outcomes(&world.script.seen().pop().unwrap().context),
        [(Disposition::Ok, "sent".to_owned())]
    );
}

#[tokio::test]
async fn t_agent_12_a_repeatable_call_in_flight_at_a_kill_is_sent_again_under_its_identifier() {
    let (mut world, session) = started(send(Some(60_000), true), None).await;
    // The process ends while the call is in flight: the task that carries
    // the run is dropped.
    tokio::select! {
        biased;
        () = async {
            while world.kit.received.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        } => {}
        _ = world.harness.drive(&session) => panic!("the call never ends"),
    }
    assert_eq!(kinds(&world.events(&session)), WHOLE[..4]);

    let outcome = resume(&mut world, &session).await;

    assert!(matches!(outcome, RunOutcome::Completed { .. }));
    // The provider held no outcome, and the call was sent again under the
    // same identifier within the time its descriptor states.
    let received = world.kit.received.lock().unwrap().clone();
    assert_eq!(received.len(), 2);
    assert_eq!(received[0], received[1]);
    assert_eq!(world.kit.outcome_asked.lock().unwrap().len(), 1);
    // The call ended once.
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert_eq!(world.outcomes(&session)[0].record.call, received[0].1);
    assert_eq!(kinds(&world.events(&session)), WHOLE);
}

#[tokio::test]
async fn t_agent_12_a_call_that_is_not_repeatable_is_shown_as_interrupted_and_not_sent_again() {
    let (mut world, session) = started(send(None, true), None).await;
    tokio::select! {
        biased;
        () = async {
            while world.kit.received.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        } => {}
        _ = world.harness.drive(&session) => panic!("the call never ends"),
    }

    let outcome = resume(&mut world, &session).await;

    assert!(matches!(outcome, RunOutcome::Completed { .. }));
    assert_eq!(world.kit.received.lock().unwrap().len(), 1);
    assert_eq!(world.kit.outcome_asked.lock().unwrap().len(), 1);
    let (disposition, text) = shown_outcomes(&world.script.seen().pop().unwrap().context).remove(0);
    assert_eq!(
        disposition,
        Disposition::Failed {
            class: Class::interrupted(),
            correctable: false
        }
    );
    assert_eq!(
        text,
        "The call was interrupted, and whether it took effect is not known."
    );
}

#[tokio::test]
async fn agent_47_a_read_in_flight_at_a_kill_is_sent_again_whatever_its_descriptor_says() {
    // A read whose descriptor states no time for repeating.
    let read = KitTool {
        descriptor: descriptor("look", ToolEffect::Read),
        label: Some(Label::default()),
        behavior: Behavior::StallOnce(Arc::new(|_| {
            Ok(outcome("seen", Some(Label::default())).into())
        })),
    };
    assert_eq!(read.descriptor.repeatable_for_ms, None);
    let (mut world, session) = started(read, None).await;
    tokio::select! {
        biased;
        () = async {
            while world.kit.received.lock().unwrap().is_empty() {
                tokio::task::yield_now().await;
            }
        } => {}
        _ = world.harness.drive(&session) => panic!("the call never ends"),
    }
    // Time passes before the process that goes on, as it does for the
    // repeatable calls of the tests above.
    world.clock.advance(120_000);

    let outcome = resume(&mut world, &session).await;

    assert!(matches!(outcome, RunOutcome::Completed { .. }));
    // The provider held no outcome, and the read was sent again under the
    // identifier it had.
    assert_eq!(world.kit.outcome_asked.lock().unwrap().len(), 1);
    let received = world.kit.received.lock().unwrap().clone();
    assert_eq!(received.len(), 2);
    assert_eq!(received[0], received[1]);
    let shown = shown_outcomes(&world.script.seen().pop().unwrap().context).remove(0);
    assert_eq!(shown, (Disposition::Ok, "seen".to_owned()));
}

/// A world whose model calls `begin`, which owes the receipt `sent`, then
/// `send`, which supplies it, and then stops, whichever process asks it.
/// The writer stops after `halt_after_events` events.
async fn owing(halt_after_events: Option<u64>) -> (World, SessionId) {
    let mut begin = descriptor("begin", ToolEffect::Read);
    begin.owes = vec![Owed::Receipt {
        name: "sent".into(),
    }];
    let mut world = World::new(
        profile(),
        vec![
            tool_with(begin, |_| Ok(outcome("begun", Some(Label::default())))),
            tool_with(descriptor("send", ToolEffect::Read), |_| {
                let mut returned = outcome("sent", Some(Label::default()));
                returned.receipts = vec!["sent".into()];
                Ok(returned)
            }),
        ],
    );
    if halt_after_events.is_some() {
        world.restart(halt_after_events);
    }
    let script = world.script.clone();
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
        script.push([match shown_outcomes(&seen.context).len() {
            0 => calls(&[("begin", json!({}))]),
            1 => calls(&[("send", json!({}))]),
            _ => says("done"),
        }]);
    }));
    let session = world.open("one").await;
    let start = TurnStart {
        parts: vec![part(PromptRole::Context, "send it")],
        ..TurnStart::default()
    };
    let started = world.harness.start(&session, start).await;
    assert_eq!(started.is_err(), halt_after_events == Some(2));
    (world, session)
}

#[tokio::test]
async fn agent_15_a_receipt_supplied_before_a_kill_is_not_owed_again() {
    // The turn no kill interrupts.
    let (world, session) = owing(None).await;
    let report = world.harness.drive(&session).await.unwrap();
    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    let whole = kinds(&world.events(&session));
    // The record of the call that supplied the receipt holds it.
    let receipts: Vec<Vec<String>> = world
        .outcomes(&session)
        .into_iter()
        .map(|outcome| outcome.record.receipts)
        .collect();
    assert_eq!(receipts, [vec![], vec!["sent".to_owned()]]);
    let supplied = whole
        .iter()
        .rposition(|kind| *kind == EventKind::ToolCallOutcome)
        .unwrap() as u64;

    // A kill at each event from the one that holds the receipt on: the run
    // that goes on from the log owes nothing, so its model is not reminded
    // and the run completes with the events of the whole turn.
    for halt in supplied + 1..whole.len() as u64 {
        let (mut world, session) = owing(Some(halt)).await;
        world.harness.drive(&session).await.unwrap_err();

        let outcome = resume(&mut world, &session).await;

        assert!(matches!(outcome, RunOutcome::Completed { .. }), "{halt}");
        assert_eq!(kinds(&world.events(&session)), whole, "{halt}");
        assert_eq!(world.kit.invoked_of("send").len(), 1, "{halt}");
    }
}

/// Yields to the other tasks of the test until the session's run awaits a
/// pending call.
async fn awaiting(world: &World, session: &SessionId) {
    while !matches!(
        world.harness.view(session).map(|view| view.status),
        Some(RunStatus::Awaiting { .. })
    ) {
        tokio::task::yield_now().await;
    }
}

/// A world whose model calls `ask`, which is pending until the kit settles
/// it, and then stops. A turn of its session is started.
async fn asking(halt_after_events: Option<u64>) -> (World, SessionId) {
    let mut world = World::new(
        profile(),
        vec![KitTool {
            descriptor: descriptor("ask", ToolEffect::Read),
            label: Some(Label::default()),
            behavior: Behavior::Pending(Arc::new(|_| {
                Ok(outcome("approved", Some(Label::default())))
            })),
        }],
    );
    if halt_after_events.is_some() {
        world.restart(halt_after_events);
    }
    let script = world.script.clone();
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
        if shown_outcomes(&seen.context).is_empty() {
            script.push([calls(&[("ask", json!({}))])]);
        } else {
            script.push([says("done")]);
        }
    }));
    let session = world.open("one").await;
    let start = TurnStart {
        parts: vec![part(PromptRole::Context, "ask")],
        ..TurnStart::default()
    };
    world.harness.start(&session, start).await.unwrap();
    (world, session)
}

/// The caller's messages in a session's durable events, each with its
/// position.
fn messages(world: &World, session: &SessionId) -> Vec<(u64, String)> {
    world
        .events(session)
        .into_iter()
        .filter_map(|event| match event.body {
            EventBody::TurnMessage(message) if message.source == MessageSource::Caller => {
                Some((event.position, message.parts[0].text.clone()))
            }
            _ => None,
        })
        .collect()
}

#[tokio::test]
async fn run_7_a_message_is_durable_before_the_call_that_delivered_it_returns() {
    // The turn no kill interrupts. The message is a durable event of the
    // session when `message` returns, before the run takes any other step.
    let (world, session) = asking(None).await;
    let (report, at) = tokio::join!(world.harness.drive(&session), async {
        awaiting(&world, &session).await;
        world
            .harness
            .message(
                &session,
                vec![part(PromptRole::Context, "and hurry")],
                &Label::default(),
            )
            .await
            .unwrap();
        let durable = messages(&world, &session);
        world.kit.settle();
        durable
    });
    assert!(matches!(
        report.unwrap().outcome,
        RunOutcome::Completed { .. }
    ));
    assert_eq!(at.len(), 1);
    assert_eq!(at[0].1, "and hurry");
    let whole = kinds(&world.events(&session));
    let sent = world.script.seen().pop().unwrap().shown;
    assert!(sent.contains("and hurry"));

    // A kill between the message and the run's next step: the writer stops
    // at the message's event. The run that goes on from the log sends its
    // model what the run no kill interrupted sent.
    let (mut world, session) = asking(Some(at[0].0 + 1)).await;
    let (driven, ()) = tokio::join!(world.harness.drive(&session), async {
        awaiting(&world, &session).await;
        // The caller is not told, and the message is durable.
        world
            .harness
            .message(
                &session,
                vec![part(PromptRole::Context, "and hurry")],
                &Label::default(),
            )
            .await
            .unwrap_err();
        world.kit.settle();
    });
    driven.unwrap_err();
    assert_eq!(world.script.seen().len(), 1);

    let outcome = resume(&mut world, &session).await;

    assert!(matches!(outcome, RunOutcome::Completed { .. }));
    assert_eq!(messages(&world, &session), at);
    assert_eq!(kinds(&world.events(&session)), whole);
    assert_eq!(world.script.seen().pop().unwrap().shown, sent);
}

#[tokio::test]
async fn t_agent_12_a_repeatable_call_is_not_sent_again_after_the_time_its_descriptor_states() {
    let (mut world, session) = started(send(Some(60_000), false), Some(5)).await;
    world.harness.drive(&session).await.unwrap_err();
    // The kit's tool has forgotten the call's identifier, and the resume
    // comes after the time the descriptor states.
    *world.kit.forgetful.lock().unwrap() = true;
    world.clock.advance(60_000);

    let outcome = resume(&mut world, &session).await;

    assert!(matches!(outcome, RunOutcome::Completed { .. }));
    assert_eq!(world.kit.outcome_asked.lock().unwrap().len(), 1);
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert_eq!(
        world.outcomes(&session)[0].record.outcome.disposition,
        Disposition::Failed {
            class: Class::interrupted(),
            correctable: false
        }
    );
}

#[tokio::test]
async fn t_agent_12_a_repeatable_call_the_provider_forgot_is_sent_again_within_its_time() {
    let (mut world, session) = started(send(Some(60_000), false), Some(5)).await;
    world.harness.drive(&session).await.unwrap_err();
    *world.kit.forgetful.lock().unwrap() = true;
    world.clock.advance(59_000);

    let outcome = resume(&mut world, &session).await;

    assert!(matches!(outcome, RunOutcome::Completed { .. }));
    let invoked = world.kit.invoked_of("send");
    assert_eq!(invoked.len(), 2);
    assert_eq!(invoked[0].context.call, invoked[1].context.call);
    assert_eq!(
        world.outcomes(&session)[0].record.outcome.disposition,
        Disposition::Ok
    );
}

#[tokio::test]
async fn t_agent_12_a_kill_after_an_outcome_is_durable_runs_no_call_again() {
    for halt in [7, 8] {
        // At 7 the writer stops at the call's outcome. At 8 the next request
        // is sent as well, and its response is never durable.
        let (mut world, session) = started(send(Some(60_000), false), Some(halt)).await;
        world.harness.drive(&session).await.unwrap_err();
        assert_eq!(kinds(&world.events(&session)), WHOLE[..7]);
        assert_eq!(world.script.seen().len(), halt as usize - 6);

        let outcome = resume(&mut world, &session).await;

        assert!(matches!(outcome, RunOutcome::Completed { .. }));
        assert!(world.kit.outcome_asked.lock().unwrap().is_empty());
        assert_eq!(world.kit.invoked_of("send").len(), 1);
        assert_eq!(kinds(&world.events(&session)), WHOLE);
        // The request after the resume holds what the one before the kill
        // held.
        let seen = world.script.seen();
        if halt == 8 {
            assert_eq!(seen[1].shown, seen[2].shown);
        }
        assert_eq!(shown_outcomes(&seen.last().unwrap().context).len(), 1);
    }
}

#[tokio::test]
async fn t_agent_12_a_kill_at_every_event_of_the_turn_resumes_to_the_same_log() {
    for halt in 2..WHOLE.len() as u64 {
        let (mut world, session) = started(send(Some(60_000), false), Some(halt)).await;
        if halt > 2 {
            world.harness.drive(&session).await.unwrap_err();
        }
        // What is durable is a prefix of the turn's events, with no partial
        // event.
        let durable = kinds(&world.events(&session));
        assert_eq!(durable, WHOLE[..durable.len()], "{halt}");

        let outcome = resume(&mut world, &session).await;

        assert!(matches!(outcome, RunOutcome::Completed { .. }), "{halt}");
        assert_eq!(kinds(&world.events(&session)), WHOLE, "{halt}");
        assert_eq!(world.kit.invoked_of("send").len(), 1, "{halt}");
        let positions: Vec<u64> = world
            .events(&session)
            .iter()
            .map(|event| event.position)
            .collect();
        assert_eq!(
            positions,
            (0..WHOLE.len() as u64).collect::<Vec<_>>(),
            "{halt}"
        );
    }
}

#[tokio::test]
async fn t_agent_12_a_terminal_state_that_is_durable_and_not_reported_is_read_from_the_log() {
    // The writer stops at the run's last event: the state is durable, and
    // the caller is told of a failure of the store.
    let (mut world, session) = started(send(Some(60_000), false), Some(10)).await;
    world.harness.drive(&session).await.unwrap_err();

    world.restart(None);

    world.store.verify(&session).unwrap();
    assert_eq!(kinds(&world.events(&session)), WHOLE);
    assert!(world.store.sessions_in_flight().unwrap().is_empty());
    assert_eq!(
        world.harness.restore(&session, None).await.unwrap(),
        SessionStatus::Open
    );
    assert_eq!(world.harness.view(&session), None);
    assert_eq!(world.kit.invoked_of("send").len(), 1);
}

#[tokio::test]
async fn t_agent_12_a_terminal_state_the_caller_was_told_of_is_in_the_log() {
    let (mut world, session) = started(send(Some(60_000), false), None).await;

    let report = world.harness.drive(&session).await.unwrap();

    // The process ends after the terminal state is durable. The log holds
    // the report, and no run is in flight to resume.
    world.restart(None);
    let events = world.events(&session);
    let EventBody::RunCompleted(ended) = &events.last().unwrap().body else {
        panic!("the last event is not the run's end");
    };
    assert_eq!(ended.report, report);
    assert!(world.store.sessions_in_flight().unwrap().is_empty());
    assert_eq!(
        world.harness.restore(&session, None).await.unwrap(),
        SessionStatus::Open
    );
    assert_eq!(world.harness.view(&session), None);
    assert_eq!(
        world.harness.drive(&session).await.unwrap_err().class,
        Class::not_found()
    );
    // The session's next turn holds the turn before it.
    world
        .turn(&session, vec![part(PromptRole::Context, "and then?")])
        .await;
    assert_eq!(world.script.seen().pop().unwrap().context.len(), 5);
}

#[tokio::test]
async fn agent_46_each_record_is_durable_before_what_follows_it_starts() {
    // What the store held as durable when each call started and when each
    // request was sent.
    let slot: Arc<Mutex<Option<Store>>> = Arc::new(Mutex::new(None));
    let observed: Arc<Mutex<Vec<Observed>>> = Arc::new(Mutex::new(Vec::new()));
    let observe = {
        let (slot, observed) = (slot.clone(), observed.clone());
        move |what: &str, session: &SessionId| {
            let store = slot.lock().unwrap().clone().unwrap();
            let events = store.events(session, 0, 1 << 20).unwrap();
            observed
                .lock()
                .unwrap()
                .push((what.to_owned(), kinds(&events)));
        }
    };
    let observing = |name: &str, effect: ToolEffect| {
        let observe = observe.clone();
        let name_owned = name.to_owned();
        tool_with(descriptor(name, effect), move |call| {
            observe(&name_owned, &call.context.session);
            Ok(outcome("ok", Some(Label::default())).into())
        })
    };
    let world = World::new(
        profile(),
        vec![
            observing("first", ToolEffect::Change),
            observing("second", ToolEffect::Change),
            observing("third", ToolEffect::Read),
        ],
    );
    *slot.lock().unwrap() = Some(world.store.clone());
    let on_request = observe.clone();
    *world.script.on_request.lock().unwrap() =
        Some(Box::new(move |seen| on_request("request", &seen.session)));
    world.script.push([
        calls(&[
            ("first", json!({})),
            ("second", json!({})),
            ("third", json!({})),
        ]),
        says("done"),
    ]);
    let session = world.open("one").await;

    world.turn(&session, vec![command("do all three")]).await;

    let observed = observed.lock().unwrap().clone();
    let at = |what: &str, nth: usize| -> Vec<EventKind> {
        observed
            .iter()
            .filter(|(name, _)| name == what)
            .nth(nth)
            .map(|(_, kinds)| kinds.clone())
            .unwrap()
    };
    let outcomes = |kinds: &[EventKind]| {
        kinds
            .iter()
            .filter(|kind| **kind == EventKind::ToolCallOutcome)
            .count()
    };
    // The run and its prompt are durable before the first request.
    assert_eq!(
        at("request", 0),
        [EventKind::SessionOpened, EventKind::TurnStarted]
    );
    // The response is durable before any of its calls starts.
    assert_eq!(at("first", 0).last(), Some(&EventKind::ModelMessage));
    // The outcome of a call that is not a read is durable before the next
    // call of the response starts.
    assert_eq!(outcomes(&at("second", 0)), 1);
    assert_eq!(outcomes(&at("third", 0)), 2);
    // Every outcome of the step is durable before the next request.
    assert_eq!(outcomes(&at("request", 1)), 3);
}

#[tokio::test]
async fn agent_47_a_resume_refuses_a_configuration_that_differs_from_the_snapshot() {
    let (mut world, session) = started(send(Some(60_000), false), Some(5)).await;
    world.harness.drive(&session).await.unwrap_err();

    // The provider is vouched for in another way than the snapshot states.
    world.reconfigure(|config| {
        let profile = config.profiles.get_mut(&"main".into()).unwrap();
        profile.providers[0].trust = TrustKind::Unvouched;
        profile.providers[0].mediator = Some("another".into());
    });
    let refused = world.harness.restore(&session, None).await.unwrap_err();

    assert_eq!(refused.class, Class::configuration());
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert_eq!(world.harness.view(&session), None);

    // A change that bears no authority is not refused.
    world.reconfigure(|config| {
        let profile = config.profiles.get_mut(&"main".into()).unwrap();
        profile.providers[0].trust = TrustKind::Mediator;
        profile.providers[0].mediator = None;
        profile.limits.tool_calls = 7;
    });
    assert_eq!(
        world.harness.restore(&session, None).await.unwrap(),
        SessionStatus::Open
    );
    // The run goes on under the limits of its snapshot.
    let report = world.harness.drive(&session).await.unwrap();
    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    let stored = world.store.session(&session).unwrap().unwrap();
    assert_eq!(stored.snapshot.profile.limits.tool_calls, 50);
}

#[tokio::test]
async fn agent_47_a_run_that_is_not_to_be_resumed_fails_with_the_class_interrupted() {
    let (mut world, session) = started(send(Some(60_000), false), Some(5)).await;
    world.harness.drive(&session).await.unwrap_err();
    world.restart(None);
    world.harness.restore(&session, None).await.unwrap();

    let report = world.harness.interrupt(&session).await.unwrap();

    let RunOutcome::Failed { failure } = &report.outcome else {
        panic!("the run did not fail");
    };
    assert_eq!(failure.class, Class::interrupted());
    // The call the response made has an outcome, and the tool was not asked
    // again.
    assert_eq!(world.outcomes(&session).len(), 1);
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert!(world.store.sessions_in_flight().unwrap().is_empty());
}

#[tokio::test]
async fn agent_52_a_session_identifier_that_names_a_path_is_refused() {
    let world = World::new(profile(), vec![]);

    for name in ["../outside", "a/b", "", ".", "a b"] {
        let refused = world.harness.open(world.request(name)).await.unwrap_err();
        assert_eq!(refused.class, Class::configuration(), "{name}");
    }
    assert!(world.store.sessions().unwrap().is_empty());
    // Every record of a session is under the work root, in the directory
    // the store names for it.
    let session = world.open("one").await;
    assert!(
        world
            .store
            .directory(&session)
            .unwrap()
            .starts_with(world.root())
    );
}
