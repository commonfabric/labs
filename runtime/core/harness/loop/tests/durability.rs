//! Durability: what is durable before what, and a run that goes on from its
//! log after its process ended (module 26, "Durability").

#![cfg(not(target_arch = "wasm32"))]

mod support;

use std::sync::{Arc, Mutex};

use harness_loop::TurnStart;
use harness_loop::{Canceled, ContextItem, ModelResponse, NativeTool, Options, RequestedCall};
use harness_records::{
    Boundary, CallId, Check, Class, Disposition, Ending, EnforcementMode, Event, EventBody,
    EventId, EventKind, Label, LimitName, LoopClass, LoopTool, MessageSource, Owed, ProfileOwed,
    PromptPart, PromptRole, RunOutcome, SessionId, SessionStatus, Subject, ToolEffect, ToolName,
    TrustKind, Usage, Verdict, usage::TokenCounts,
};
use harness_store::Store;
use serde_json::json;
use support::*;

/// The tool `send`, which changes something outside the session.
fn send(repeatable_for_ms: Option<u64>, stall: bool) -> KitTool {
    let mut send = descriptor("send", ToolEffect::Change);
    send.repeatable_for_ms = repeatable_for_ms;
    let run: Run = Arc::new(|_| Ok(outcome("sent", Some(Label::default()))));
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

#[tokio::test]
async fn agent_18_a_cancel_that_was_accepted_cancels_the_run_a_later_process_resumes() {
    // The request to cancel arrives while the model answers, or while a
    // call is in flight. The process is killed once the request is
    // durable, before its run has a terminal state.
    for in_a_call in [false, true] {
        let wait = KitTool {
            descriptor: descriptor("wait", ToolEffect::Read),
            label: Some(Label::default()),
            behavior: Behavior::Hang,
        };
        let mut world = World::new(profile(), vec![wait]);
        // The session's opening, the turn's start, the response with its
        // attempt where a call is in flight, and the request to cancel.
        let before: usize = if in_a_call { 5 } else { 2 };
        world.restart(Some(before as u64 + 1));
        world.script.push([if in_a_call {
            calls(&[("wait", json!({}))])
        } else {
            Reply::Hang
        }]);
        let session = world.open("one").await;
        let start = TurnStart {
            parts: vec![part(PromptRole::Context, "go")],
            ..TurnStart::default()
        };
        world.harness.start(&session, start).await.unwrap();

        let (killed, answered) = tokio::join!(world.harness.drive(&session), async {
            if in_a_call {
                world.called(None).await;
            } else {
                world.requested().await;
            }
            world.harness.cancel(&session).await
        });

        // The process ended before it answered the request and before its
        // run ended. The request is the log's last event.
        assert_eq!(killed.unwrap_err().class.as_str(), "store", "{in_a_call}");
        assert_eq!(answered.unwrap_err().class.as_str(), "store", "{in_a_call}");
        let events = world.events(&session);
        assert_eq!(events.len(), before + 1);
        let EventBody::CancelRequested(_) = &events[before].body else {
            panic!("the last event is {:?}", events[before].body.kind());
        };
        assert_eq!(events[before].turn, events[1].turn);
        assert_eq!(events[before].run, events[1].run);

        // The process that resumes the run cancels it: it sends no request
        // and no call.
        world.script.push([says("never sent")]);
        let outcome = resume(&mut world, &session).await;

        assert_eq!(outcome, RunOutcome::Cancelled, "{in_a_call}");
        assert_eq!(world.script.seen().len(), 1, "{in_a_call}");
        let received = world.kit.received.lock().unwrap().len();
        assert_eq!(received, usize::from(in_a_call));
        let mut expected = vec![EventKind::SessionOpened, EventKind::TurnStarted];
        if in_a_call {
            expected.extend([
                EventKind::ModelAttempt,
                EventKind::Usage,
                EventKind::ModelMessage,
            ]);
        }
        expected.push(EventKind::CancelRequested);
        if in_a_call {
            // The call that had no outcome is recorded as interrupted.
            expected.push(EventKind::ToolCallOutcome);
            assert_eq!(
                world.outcomes(&session)[0].record.outcome.disposition,
                Disposition::Failed {
                    class: Class::interrupted(),
                    correctable: false
                }
            );
        }
        expected.push(EventKind::RunCancelled);
        assert_eq!(kinds(&world.events(&session)), expected, "{in_a_call}");
    }
}

#[tokio::test]
async fn agent_18_a_refused_change_does_not_hide_a_sent_read_after_restart() {
    let mut read = tool("read", ToolEffect::Read, "");
    read.descriptor.concurrent = true;
    read.behavior = Behavior::Hang;
    let mut world = World::new(profile(), vec![send(None, false), read]);
    world
        .script
        .push([calls(&[("send", json!({})), ("read", json!({}))])]);
    let session = world.open("one").await;
    world
        .harness
        .start(
            &session,
            TurnStart {
                parts: vec![part(PromptRole::Context, "look")],
                ..TurnStart::default()
            },
        )
        .await
        .unwrap();
    // Neither outcome is durable when the read starts. The first call
    // lacks evidence and shares the read's group.
    tokio::select! {
        biased;
        () = world.called(Some("read")) => {}
        _ = world.harness.drive(&session) => panic!("the read never ends"),
    }
    world.harness.cancel(&session).await.unwrap();
    assert_eq!(resume(&mut world, &session).await, RunOutcome::Cancelled);
    let records = world.outcomes(&session);
    assert_eq!(records.len(), 2);
    assert!(matches!(
        records[0].record.outcome.disposition,
        Disposition::Refused { .. }
    ));
    let read = &records[1].record;
    assert_eq!(
        *world.kit.canceled.lock().unwrap(),
        std::slice::from_ref(&read.call)
    );
    assert_eq!(
        *world.kit.outcome_asked.lock().unwrap(),
        std::slice::from_ref(&read.call)
    );
    assert!(
        read.outcome
            .view
            .as_ref()
            .unwrap()
            .text
            .contains("effect is unknown")
    );
}

#[tokio::test]
async fn agent_18_a_cancel_sent_again_before_the_run_is_resumed_is_stored_once() {
    // The process ended once the request was durable, so its caller has no
    // answer and asks the next process again.
    let mut world = World::new(profile(), vec![]);
    world.restart(Some(3));
    world.script.push([Reply::Hang]);
    let session = world.open("one").await;
    let start = TurnStart {
        parts: vec![part(PromptRole::Context, "go")],
        ..TurnStart::default()
    };
    world.harness.start(&session, start).await.unwrap();
    let (killed, answered) = tokio::join!(world.harness.drive(&session), async {
        world.requested().await;
        world.harness.cancel(&session).await
    });
    assert!(killed.is_err() && answered.is_err());

    world.restart(None);
    world.harness.restore(&session, None).await.unwrap();
    world.harness.cancel(&session).await.unwrap();
    let report = world.harness.drive(&session).await.unwrap();

    assert_eq!(report.outcome, RunOutcome::Cancelled);
    assert_eq!(
        kinds(&world.events(&session)),
        [
            EventKind::SessionOpened,
            EventKind::TurnStarted,
            EventKind::CancelRequested,
            EventKind::RunCancelled,
        ]
    );
}

#[tokio::test]
async fn agent_18_a_change_of_a_canceled_run_is_recorded_where_it_took_effect_and_never_invoked() {
    // The change was in flight when the process was killed after the
    // request to cancel. By the resume its provider holds its outcome, or
    // does not, in which case it may be sent again by its descriptor.
    for took_effect in [true, false] {
        let place = KitTool {
            descriptor: harness_records::ToolDescriptor {
                repeatable_for_ms: Some(60_000),
                ..descriptor("place", ToolEffect::Change)
            },
            label: Some(Label::default()),
            behavior: Behavior::Hang,
        };
        let mut world = World::new(profile(), vec![place]);
        world.script.push([calls(&[("place", json!({}))])]);
        // The opening, the start, the response with its attempt, and the
        // request to cancel.
        world.restart(Some(6));
        let session = world.open("one").await;
        let start = TurnStart {
            parts: vec![command("place it")],
            ..TurnStart::default()
        };
        world.harness.start(&session, start).await.unwrap();
        let (killed, _) = tokio::join!(world.harness.drive(&session), async {
            world.called(None).await;
            world.harness.cancel(&session).await
        });
        assert!(killed.is_err());
        let received = || world.kit.received.lock().unwrap().clone();
        let before = received();
        let told = world.kit.canceled.lock().unwrap().len();
        if took_effect {
            let call = before[0].1.clone();
            let placed = outcome("placed", Some(Label::default()));
            world.kit.outcomes.lock().unwrap().insert(call, placed);
        }

        let ended = resume(&mut world, &session).await;

        assert_eq!(ended, RunOutcome::Cancelled);
        assert_eq!(world.kit.received.lock().unwrap().len(), before.len());
        let recorded = &world.outcomes(&session)[0].record.outcome.disposition;
        if took_effect {
            assert_eq!(*recorded, Disposition::Ok);
        } else {
            assert!(
                matches!(recorded, Disposition::Failed { class, .. } if *class == Class::interrupted())
            );
        }
        let told = world.kit.canceled.lock().unwrap().len() - told;
        assert_eq!(told, 1);
    }
}

#[tokio::test]
async fn agent_10_a_run_killed_at_its_limit_on_output_is_at_it_after_a_resume() {
    let mut profile = profile();
    profile.limits.output_bytes = 1;
    let mut world = World::new(profile, vec![]);
    world.script.push([calls(&[("no_such_tool", json!({}))])]);
    world.script.push([says("never sent")]);
    // The opening, the start, and the response with its attempt. The input
    // of its call and its text are above the limit.
    world.restart(Some(5));

    let session = world.open("one").await;
    let start = TurnStart {
        parts: vec![part(PromptRole::Context, "go")],
        ..TurnStart::default()
    };
    world.harness.start(&session, start).await.unwrap();
    assert!(world.harness.drive(&session).await.is_err());

    let RunOutcome::Failed { failure } = resume(&mut world, &session).await else {
        panic!("the run did not fail");
    };
    assert_eq!(failure.limit, Some(LimitName::OutputBytes));
    assert_eq!(world.script.seen().len(), 1);
}

/// The events of the turn that no kill interrupts.
const WHOLE: [EventKind; 12] = [
    EventKind::SessionOpened,
    EventKind::TurnStarted,
    EventKind::ModelAttempt,
    EventKind::Usage,
    EventKind::ModelMessage,
    EventKind::Decision,
    EventKind::Decision,
    EventKind::ToolCallOutcome,
    EventKind::ModelAttempt,
    EventKind::Usage,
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
    let (mut world, session) = started(send(Some(60_000), false), Some(5)).await;
    let killed = world.harness.drive(&session).await;
    assert_eq!(killed.unwrap_err().class.as_str(), "store");
    assert_eq!(kinds(&world.events(&session)), WHOLE[..5]);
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
    let (mut world, session) = started(send(Some(60_000), false), Some(6)).await;
    world.harness.drive(&session).await.unwrap_err();
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert_eq!(kinds(&world.events(&session)), WHOLE[..5]);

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
        () = world.called(None) => {}
        _ = world.harness.drive(&session) => panic!("the call never ends"),
    }
    assert_eq!(kinds(&world.events(&session)), WHOLE[..5]);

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
        () = world.called(None) => {}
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
        behavior: Behavior::StallOnce(Arc::new(|_| Ok(outcome("seen", Some(Label::default()))))),
    };
    assert_eq!(read.descriptor.repeatable_for_ms, None);
    let (mut world, session) = started(read, None).await;
    tokio::select! {
        biased;
        () = world.called(None) => {}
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
async fn agent_16_submit_result_without_finish_completes_in_one_request_even_on_resume() {
    let mut profile = profile();
    profile.loop_tools = vec![LoopTool::SubmitResult];
    profile.limits.model_requests = 1;
    profile.limits.tool_calls = 1;
    profile.owes = vec![ProfileOwed::Result {
        schema: json!({"type":"integer"}).into(),
        shown: None,
    }];
    let start = async |halt: Option<u64>| {
        let mut world = World::new(profile.clone(), vec![]);
        if halt.is_some() {
            world.restart(halt);
        }
        world.script.push([respond(ModelResponse {
            text: Some("Seven".into()),
            calls: vec![RequestedCall {
                tool: "submit_result".into(),
                input: json!({"result":7}),
            }],
            ..Default::default()
        })]);
        let session = world.open("one").await;
        let turn = TurnStart {
            parts: vec![command("Give the answer")],
            ..TurnStart::default()
        };
        world.harness.start(&session, turn).await.unwrap();
        (world, session)
    };

    let (world, session) = start(None).await;
    let report = world.harness.drive(&session).await.unwrap();
    assert_eq!(
        report.outcome,
        RunOutcome::Completed {
            result: Some(json!(7)),
            message: Some("Seven".into()),
            ending: Ending::Completed,
        }
    );
    assert_eq!(world.script.seen().len(), 1);

    // Stop the next run just after the accepted submission is durable.
    let whole = kinds(&world.events(&session));
    let submitted = whole
        .iter()
        .position(|kind| *kind == EventKind::ToolCallOutcome)
        .unwrap();
    let (mut world, session) = start(Some(submitted as u64 + 1)).await;
    world.harness.drive(&session).await.unwrap_err();
    assert_eq!(resume(&mut world, &session).await, report.outcome);
    assert_eq!(world.script.seen().len(), 1);
    assert_eq!(kinds(&world.events(&session)), whole);
}

#[tokio::test]
async fn agent_17_a_run_is_told_of_a_blank_response_once_whatever_a_kill_interrupts() {
    let mut profile = profile();
    profile.loop_tools = vec![LoopTool::SubmitResult];
    profile.owes = vec![ProfileOwed::Result {
        schema: json!({"type":"integer"}).into(),
        shown: None,
    }];
    // How many notices the last request held.
    let told = |world: &World| {
        let last = world.script.seen().pop().unwrap();
        last.context
            .iter()
            .filter(|item| {
                matches!(item, ContextItem::Prompt { text, .. }
                    if text.starts_with("Host completion check"))
            })
            .count()
    };
    // The model answers nothing, whichever process asks it.
    let start = async |halt: Option<u64>| {
        let mut world = World::new(profile.clone(), vec![]);
        if halt.is_some() {
            world.restart(halt);
        }
        let script = world.script.clone();
        *world.script.on_request.lock().unwrap() = Some(Box::new(move |_| {
            script.push([respond(ModelResponse::default())]);
        }));
        let session = world.open("one").await;
        let turn = TurnStart {
            parts: vec![command("Give the answer")],
            ..TurnStart::default()
        };
        world.harness.start(&session, turn).await.unwrap();
        (world, session)
    };

    let (world, session) = start(None).await;
    let outcome = world.harness.drive(&session).await.unwrap().outcome;
    assert!(matches!(outcome, RunOutcome::Failed { .. }));
    let whole = kinds(&world.events(&session));
    assert_eq!(world.script.seen().len(), 2);
    assert_eq!(told(&world), 1);

    // The process ends once the blank response is durable, and once the
    // notice is.
    for last in [EventKind::ModelMessage, EventKind::TurnMessage] {
        let halt = whole.iter().position(|kind| *kind == last).unwrap() as u64 + 1;
        let (mut world, session) = start(Some(halt)).await;
        world.harness.drive(&session).await.unwrap_err();
        assert_eq!(resume(&mut world, &session).await, outcome);
        assert_eq!(kinds(&world.events(&session)), whole);
        assert_eq!(told(&world), 1);
    }
}

#[tokio::test]
async fn agent_10_a_run_is_told_once_that_two_requests_remain_whatever_a_kill_interrupts() {
    let mut profile = profile();
    profile.limits.model_requests = 3;
    profile.loop_tools = vec![LoopTool::SubmitResult];
    profile.owes = vec![ProfileOwed::Result {
        schema: json!({"type":"integer"}).into(),
        shown: None,
    }];
    // How many notices the last request held.
    let told = |world: &World| {
        let last = world.script.seen().pop().unwrap();
        last.context
            .iter()
            .filter(|item| {
                matches!(item, ContextItem::Prompt { text, .. }
                    if text.starts_with("Host turn budget: two model turns remain"))
            })
            .count()
    };
    // The model stops in words, so that it is also reminded of its result as
    // often as a run is.
    let start = async |halt: Option<u64>| {
        let mut world = World::new(profile.clone(), vec![]);
        if halt.is_some() {
            world.restart(halt);
        }
        let script = world.script.clone();
        *world.script.on_request.lock().unwrap() = Some(Box::new(move |_| {
            script.push([says("done")]);
        }));
        let session = world.open("one").await;
        let turn = TurnStart {
            parts: vec![command("Give the answer")],
            ..TurnStart::default()
        };
        world.harness.start(&session, turn).await.unwrap();
        (world, session)
    };

    let (world, session) = start(None).await;
    let outcome = world.harness.drive(&session).await.unwrap().outcome;
    let whole = kinds(&world.events(&session));
    assert_eq!(world.script.seen().len(), 3);
    assert_eq!(told(&world), 1);

    // The process ends once the notice is durable.
    let notice = whole
        .iter()
        .position(|kind| *kind == EventKind::TurnMessage)
        .unwrap() as u64;
    let (mut world, session) = start(Some(notice + 1)).await;
    world.harness.drive(&session).await.unwrap_err();
    assert_eq!(resume(&mut world, &session).await, outcome);
    assert_eq!(kinds(&world.events(&session)), whole);
    assert_eq!(told(&world), 1);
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
            EventBody::TurnMessage(message) if message.source == MessageSource::Caller => Some((
                event.position,
                message.parts[0].content.as_text().unwrap().to_owned(),
            )),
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
        world.awaiting(&session).await;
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
        world.awaiting(&session).await;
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
    let (mut world, session) = started(send(Some(60_000), false), Some(6)).await;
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
    let (mut world, session) = started(send(Some(60_000), false), Some(6)).await;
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
    for halt in [8, 9] {
        // At 7 the writer stops at the call's outcome. At 8 the next request
        // is sent as well, and its response is never durable.
        let (mut world, session) = started(send(Some(60_000), false), Some(halt)).await;
        world.harness.drive(&session).await.unwrap_err();
        assert_eq!(kinds(&world.events(&session)), WHOLE[..8]);
        assert_eq!(world.script.seen().len(), halt as usize - 7);

        let outcome = resume(&mut world, &session).await;

        assert!(matches!(outcome, RunOutcome::Completed { .. }));
        assert!(world.kit.outcome_asked.lock().unwrap().is_empty());
        assert_eq!(world.kit.invoked_of("send").len(), 1);
        assert_eq!(kinds(&world.events(&session)), WHOLE);
        // The request after the resume holds what the one before the kill
        // held.
        let seen = world.script.seen();
        if halt == 9 {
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
    let (mut world, session) = started(send(Some(60_000), false), Some(12)).await;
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
            Ok(outcome("ok", Some(Label::default())))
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
    let (mut world, session) = started(send(Some(60_000), false), Some(6)).await;
    world.harness.drive(&session).await.unwrap_err();

    // The provider is vouched for in another way than the snapshot states.
    world.reconfigure(|config| {
        let profile = config.profiles.get_mut(&"main".into()).unwrap();
        profile.providers[0].trust = TrustKind::Unvouched;
        profile.providers[0].mediator = Some("another".into());
    });
    let refused = world.harness.restore(&session, None).await.unwrap_err();

    assert_eq!(refused.class, Class::configuration());
    assert_eq!(refused.field.as_deref(), Some("providers"));
    assert_eq!(world.kit.invoked_of("send").len(), 1);
    assert_eq!(world.harness.view(&session), None);
    // The run ends, and says what differs and not how (RUN-25).
    let events = world.events(&session);
    let EventBody::RunFailed(ended) = &events.last().unwrap().body else {
        panic!("the run did not fail");
    };
    let RunOutcome::Failed { failure } = &ended.report.outcome else {
        panic!("the run did not fail");
    };
    assert_eq!(failure.class, Class::interrupted());
    assert!(failure.message.contains("`providers`"));
    assert!(!failure.message.contains("another"));
    // No traffic goes to a provider whose authority could not be restored.
    assert!(world.kit.canceled.lock().unwrap().is_empty());
    assert!(world.kit.outcome_asked.lock().unwrap().is_empty());
    let closed = &world.outcomes(&session)[0].record.outcome;
    assert_eq!(
        closed.disposition,
        Disposition::Failed {
            class: Class::interrupted(),
            correctable: false
        }
    );
    assert!(
        closed
            .view
            .as_ref()
            .unwrap()
            .text
            .contains("effect is unknown")
    );
    assert!(world.store.sessions_in_flight().unwrap().is_empty());

    // A change that bears no authority is not refused.
    let (mut world, session) = started(send(Some(60_000), false), Some(6)).await;
    world.harness.drive(&session).await.unwrap_err();
    world.reconfigure(|config| {
        let profile = config.profiles.get_mut(&"main".into()).unwrap();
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
async fn agent_18_a_restart_at_the_deadline_or_without_resume_closes_a_sent_change() {
    for expired in [true, false] {
        for known in [true, false] {
            let (mut world, session) = started(send(Some(60_000), true), None).await;
            tokio::select! {
                biased;
                () = world.called(None) => {}
                _ = world.harness.drive(&session) => panic!("the call never ends"),
            }
            let id = world.kit.received.lock().unwrap()[0].1.clone();
            if known {
                *world.kit.on_cancel.lock().unwrap() =
                    Some(outcome("delivered", Some(Label::default())));
            }
            world.restart(None);
            world.harness.restore(&session, None).await.unwrap();
            let report = if expired {
                world.clock.advance(profile().limits.elapsed_ms);
                world.harness.drive(&session).await.unwrap()
            } else {
                world.harness.interrupt(&session).await.unwrap()
            };
            let RunOutcome::Failed { failure } = report.outcome else {
                panic!("the run must fail");
            };
            if expired {
                assert_eq!(failure.limit, Some(LimitName::ElapsedTime));
            } else {
                assert_eq!(failure.class, Class::interrupted());
            }
            assert_eq!(world.kit.received.lock().unwrap().len(), 1);
            assert_eq!(
                *world.kit.canceled.lock().unwrap(),
                std::slice::from_ref(&id)
            );
            assert_eq!(*world.kit.outcome_asked.lock().unwrap(), [id]);
            let records = world.outcomes(&session);
            assert_eq!(records.len(), 1);
            let shown = &records[0].record.outcome.view.as_ref().unwrap().text;
            if known {
                assert_eq!(shown, "delivered");
            } else {
                assert!(shown.contains("was sent") && shown.contains("effect is unknown"));
            }
        }
    }
}

#[tokio::test]
async fn run_27_interrupting_a_superseded_run_asks_no_provider_about_a_sent_call() {
    let (mut world, session) = started(send(Some(60_000), true), None).await;
    tokio::select! {
        biased;
        () = world.called(None) => {}
        _ = world.harness.drive(&session) => panic!("the call never ends"),
    }
    world.restart(None);
    world.harness.restore(&session, None).await.unwrap();
    let lease = Canceled::new();
    lease.supersede();
    world.harness.adopt(&session, lease);

    let report = world.harness.interrupt(&session).await.unwrap();

    let RunOutcome::Failed { failure } = report.outcome else {
        panic!("the run must fail");
    };
    assert_eq!(failure.class, Class::superseded());
    assert_eq!(world.kit.received.lock().unwrap().len(), 1);
    assert!(world.kit.canceled.lock().unwrap().is_empty());
    assert!(world.kit.outcome_asked.lock().unwrap().is_empty());
}

#[tokio::test]
async fn agent_47_a_run_that_is_not_to_be_resumed_fails_with_the_class_interrupted() {
    let (mut world, session) = started(send(Some(60_000), false), Some(6)).await;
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

/// The tools of the run that AGENT-47 resumes: a read, a change that may be
/// sent again within a minute, a change that may not, and the child's read.
fn resumable_tools() -> Vec<KitTool> {
    let mut change = tool("change", ToolEffect::Change, "changed");
    change.descriptor.repeatable_for_ms = Some(60_000);
    vec![
        tool("look", ToolEffect::Read, "seen"),
        change,
        tool("send", ToolEffect::Change, "sent"),
        tool("peek", ToolEffect::Read, "peeked"),
    ]
}

/// `reply` with the usage the service reports for it, and the more specific
/// name of the model it reports.
fn reported(reply: Reply) -> Reply {
    let Reply::Respond(response) = reply else {
        return reply;
    };
    respond(ModelResponse {
        model: Some("model-2026-12".into()),
        usage: Some(Usage {
            model: "model".into(),
            tokens: TokenCounts {
                input: Some(100),
                output: Some(20),
                ..TokenCounts::default()
            },
            reported_cost: None,
            estimated_cost: None,
            estimate_gap: None,
            observed_model: None,
        }),
        ..*response
    })
}

/// A world for the run that AGENT-47 resumes, whose writer stops after
/// `halt_after_events` events of the store, the parent's and the child's
/// together. The parent's model reads, then makes two changes in one
/// response, then delegates to a child that reads and returns, and then
/// stops; the child's model reads and then returns. Each process's model
/// answers by what its request holds.
fn resumable(halt_after_events: Option<u64>) -> World {
    resumable_with(halt_after_events, Options::default().inline_bytes)
}

/// The world of [`resumable`] in which every input and output larger than
/// `inline_bytes` is a file beside the store.
fn resumable_with(halt_after_events: Option<u64>, inline_bytes: u64) -> World {
    let mut parent = profile();
    parent.loop_tools = vec![LoopTool::Finish, LoopTool::Delegate];
    parent.child_profiles = vec!["helper".into()];
    let mut helper = profile();
    helper.providers[0].tools = vec![ToolName::new("peek").unwrap()];
    helper.working_directory = "/helper".into();
    let mut world = World::with(parent, resumable_tools(), |config| {
        config.profiles.insert("helper".into(), helper);
        config.options.inline_bytes = inline_bytes;
    });
    if halt_after_events.is_some() {
        world.restart(halt_after_events);
    }
    let script = world.script.clone();
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
        let child = seen.session.as_str().starts_with("child-");
        script.push([reported(
            match (child, shown_outcomes(&seen.context).len()) {
                (false, 0) => calls(&[("look", json!({}))]),
                (false, 1) => calls(&[("change", json!({})), ("send", json!({}))]),
                (false, 3) => calls(&[(
                    "delegate",
                    json!({ "goal": "count the files", "profile": "helper", "handles": [] }),
                )]),
                (true, 0) => calls(&[("peek", json!({}))]),
                (true, _) => says("three files"),
                (false, _) => says("done"),
            },
        )]);
    }));
    world
}

/// The turn of the run that AGENT-47 resumes. Its command's capture is
/// named, so that each world's turn is recorded alike.
fn resumable_turn() -> TurnStart {
    TurnStart {
        parts: vec![PromptPart {
            evidence: Some(captured("console", "change it and send it", "capture-1")),
            ..command("change it and send it")
        }],
        idempotency_key: Some("turn-1".into()),
        ..TurnStart::default()
    }
}

/// Every session's durable events, by session, in the order the store
/// created the sessions.
fn logs(world: &World) -> Vec<(SessionId, Vec<Event>)> {
    world
        .store
        .sessions()
        .unwrap()
        .into_iter()
        .map(|listed| {
            let events = world.events(&listed.id);
            (listed.id, events)
        })
        .collect()
}

/// The log `whole` as a resumed run records it where it did not send the
/// call `call` again: the call's outcome is `interrupted`, no label of an
/// outcome the call never returned is checked, and the events that follow
/// take the positions and the identifiers that are then theirs.
fn with_interrupted(whole: &[Event], call: &CallId, interrupted: &Event) -> Vec<Event> {
    let mut expected: Vec<Event> = Vec::new();
    for event in whole {
        let event = match &event.body {
            EventBody::Decision(decision)
                if decision.check == Check::Ceiling
                    && decision.subject == Subject::Call(call.clone()) =>
            {
                continue;
            }
            EventBody::ToolCallOutcome(outcome) if outcome.record.call == *call => {
                interrupted.clone()
            }
            _ => event.clone(),
        };
        let position = expected.len() as u64;
        expected.push(Event {
            id: EventId(format!("{}-e{position}", event.session)),
            position,
            ..event
        });
    }
    expected
}

/// The logs of every session, by session.
type Logs = Vec<(SessionId, Vec<Event>)>;

/// Opens the session `one` of the world `world` makes, and carries the turn
/// `turn` to its terminal state with no halt. Returns the world, the
/// session, the run's report, and the logs.
async fn never_halted(
    world: fn(Option<u64>) -> World,
    turn: fn() -> TurnStart,
) -> (World, SessionId, harness_records::TerminalReport, Logs) {
    let world = world(None);
    let session = world.open("one").await;
    world.harness.start(&session, turn()).await.unwrap();
    let report = world.harness.drive(&session).await.unwrap();
    assert!(matches!(report.outcome, RunOutcome::Completed { .. }));
    let logs = logs(&world);
    // An event's identifier is its session's and its position.
    for (session, events) in &logs {
        for event in events {
            assert_eq!(event.id.as_str(), format!("{session}-e{}", event.position));
        }
    }
    (world, session, report, logs)
}

/// Opens the session `one` of the world `world` makes with its writer
/// stopped after `halt` events of the store, and carries the turn `turn` as
/// far as the store lets it. What is durable then is the start of each log
/// of `whole`, the logs of the run no halt interrupted. Then a new process
/// opens the store, restores the session, starts the turn again where its
/// caller was not told it started, and resumes the run to its terminal
/// state. Returns that world, what was durable at the halt, and the logs.
async fn halted_and_resumed(
    world: fn(Option<u64>) -> World,
    turn: fn() -> TurnStart,
    halt: u64,
    whole: &Logs,
) -> (World, Logs, Logs) {
    let mut world = world(Some(halt));
    let session = world.open("one").await;
    let started = world.harness.start(&session, turn()).await;
    if started.is_ok() {
        world.harness.drive(&session).await.unwrap_err();
    }
    // What is durable is the start of each log, with no partial event.
    let durable = logs(&world);
    for ((session, events), (_, expected)) in durable.iter().zip(whole) {
        assert_eq!(*events, expected[..events.len()], "{halt}: {session}");
    }

    world.restart(None);
    for (session, _) in &durable {
        world.store.verify(session).unwrap();
    }
    // Restoring the session stores nothing.
    world.harness.restore(&session, None).await.unwrap();
    assert_eq!(logs(&world), durable, "{halt}");
    // A caller that was not told the turn started starts it again, under
    // its key.
    if started.is_err() {
        world.harness.start(&session, turn()).await.unwrap();
    }
    // The process resumes the session it holds a run of. A child is
    // resumed by its parent's run.
    let in_flight: Vec<SessionId> = world
        .store
        .sessions_in_flight()
        .unwrap()
        .into_iter()
        .filter(|listed| listed.parent.is_none())
        .map(|listed| listed.id)
        .collect();
    if !in_flight.is_empty() {
        assert_eq!(in_flight, std::slice::from_ref(&session), "{halt}");
        let report = world.harness.drive(&session).await.unwrap();
        assert!(
            matches!(report.outcome, RunOutcome::Completed { .. }),
            "{halt}"
        );
    }
    let resumed = logs(&world);
    (world, durable, resumed)
}

#[tokio::test]
async fn agent_47_a_run_halted_at_any_event_and_resumed_records_the_log_of_one_never_halted() {
    let (world, session, report, whole) = never_halted(resumable, resumable_turn).await;
    // The run made each kind of call, and started a child, whose usage its
    // report counts.
    assert_eq!(whole.len(), 2);
    for tool in ["look", "change", "send", "peek"] {
        assert_eq!(world.kit.invoked_of(tool).len(), 1, "{tool}");
    }
    assert_eq!(report.usage.direct.records, 4);
    assert_eq!(report.usage.with_children.records, 6);
    let send = world.outcomes(&session)[2].record.call.clone();
    let total: usize = whole.iter().map(|(_, events)| events.len()).sum();

    // The same run, with the process killed once the store has written
    // `halt` events, and a new process resuming it from the log.
    let mut interrupted_at = Vec::new();
    for halt in 1..total as u64 {
        let (world, durable, resumed) =
            halted_and_resumed(resumable, resumable_turn, halt, &whole).await;

        // The logs are those of the run no halt interrupted, with their
        // identifiers and their times. No change took effect twice.
        assert_eq!(world.kit.invoked_of("change").len(), 1, "{halt}");
        let interrupted = world.outcomes(&session).into_iter().find(|outcome| {
            outcome.record.outcome.disposition
                == Disposition::Failed {
                    class: Class::interrupted(),
                    correctable: false,
                }
        });
        let Some(interrupted) = interrupted else {
            assert_eq!(resumed, whole, "{halt}");
            assert_eq!(world.kit.invoked_of("send").len(), 1, "{halt}");
            continue;
        };
        // Apart from the outcome of a call that is not repeatable and that
        // the process killed had not sent: the process that resumed did not
        // send it either, and told the model it was interrupted.
        interrupted_at.push(halt);
        assert_eq!(interrupted.record.call, send, "{halt}");
        assert!(world.kit.invoked_of("send").is_empty(), "{halt}");
        assert_eq!(interrupted.raw.as_ref().unwrap().outcome, None);
        let (_, parent) = &durable[0];
        let EventBody::ToolCallOutcome(last) = &parent.last().unwrap().body else {
            panic!("{halt}: the last durable event is not an outcome");
        };
        assert_eq!(last.record.tool, "change", "{halt}");
        let event = resumed[0]
            .1
            .iter()
            .find(|event| {
                matches!(&event.body, EventBody::ToolCallOutcome(outcome)
                    if outcome.record.call == send)
            })
            .unwrap();
        assert_eq!(
            resumed[0].1,
            with_interrupted(&whole[0].1, &send, event),
            "{halt}"
        );
        assert_eq!(resumed[1], whole[1], "{halt}");
    }
    // One halt fell between the outcome of `change` and the start of `send`.
    assert_eq!(interrupted_at.len(), 1);
}

/// The world of [`resumable`] in which every input and output is a file.
fn filed(halt_after_events: Option<u64>) -> World {
    resumable_with(halt_after_events, 0)
}

#[tokio::test]
async fn agent_43_a_failure_of_the_store_in_a_child_stops_its_parent_as_one_in_the_parent_does() {
    let (_, session, _, whole) = never_halted(filed, resumable_turn).await;
    let total: usize = whole.iter().map(|(_, events)| events.len()).sum();

    let mut stopped_at = Vec::new();
    for halt in 1..total as u64 {
        // The process is killed while the child's run is in flight and its
        // log holds a response whose call's input is a file.
        let mut world = filed(Some(halt));
        let session = world.open("one").await;
        if world
            .harness
            .start(&session, resumable_turn())
            .await
            .is_err()
        {
            continue;
        }
        world.harness.drive(&session).await.unwrap_err();
        world.restart(None);
        let child = world
            .store
            .sessions_in_flight()
            .unwrap()
            .into_iter()
            .find(|listed| listed.parent.is_some())
            .map(|listed| listed.id);
        let Some(child) = child else {
            continue;
        };
        let filed = world.events(&child).iter().any(|event| {
            matches!(&event.body, EventBody::ModelMessage(message)
                if !message.calls.is_empty())
        });
        if !filed {
            continue;
        }
        stopped_at.push(halt);
        let durable = logs(&world);

        // A new process finds the child's file gone: the store fails in the
        // child's run and in no other.
        let files = world.store.directory(&child).unwrap();
        let aside = world.root().join("aside");
        std::fs::rename(&files, &aside).unwrap();
        world.harness.restore(&session, None).await.unwrap();
        let failure = world.harness.drive(&session).await.unwrap_err();

        // The parent stops as a failure of the store in its own run stops
        // it: its drive returns the store's failure, it records nothing,
        // and its run is still in flight.
        assert_eq!(failure.boundary, Boundary::Store, "{halt}");
        assert_eq!(failure.class, Class::from(LoopClass::Store), "{halt}");
        assert_eq!(logs(&world), durable, "{halt}");
        let in_flight: Vec<SessionId> = world
            .store
            .sessions_in_flight()
            .unwrap()
            .into_iter()
            .map(|listed| listed.id)
            .collect();
        assert!(in_flight.contains(&session), "{halt}");

        // Once the store holds the file again, the run is resumed to the
        // log of a run no failure interrupted.
        std::fs::rename(&aside, &files).unwrap();
        let report = world.harness.drive(&session).await.unwrap();
        assert!(
            matches!(report.outcome, RunOutcome::Completed { .. }),
            "{halt}"
        );
        assert_eq!(logs(&world), whole, "{halt}");
    }
    // The child's run was in flight with such a response at more than one
    // halt.
    assert!(stopped_at.len() > 1, "{stopped_at:?}");
    assert_eq!(whole[0].0, session);
}

/// A world whose profile observes, and turns on a native tool that sends a
/// request's content where only what anyone may read may go. The model
/// reads what only alice may read, so its next request is recorded as a gap
/// and sent; then it stops.
fn observing(halt_after_events: Option<u64>) -> World {
    let mut profile = profile();
    profile.enforcement = EnforcementMode::Observe;
    profile.ceiling = secret("alice");
    profile.model.native_tools = vec!["web_search".into()];
    let read = tool_with(descriptor("read", ToolEffect::Read), |_| {
        Ok(outcome("alice's notes", Some(secret("alice"))))
    });
    let mut world = World::new(profile, vec![read]);
    {
        let mut support = world.script.support.lock().unwrap();
        support.service = secret("alice");
        support.native_tools = vec![NativeTool {
            name: "web_search".into(),
            destination: Label::default(),
        }];
    }
    if halt_after_events.is_some() {
        world.restart(halt_after_events);
    }
    let script = world.script.clone();
    *world.script.on_request.lock().unwrap() = Some(Box::new(move |seen| {
        script.push([if shown_outcomes(&seen.context).is_empty() {
            calls(&[("read", json!({}))])
        } else {
            says("done")
        }]);
    }));
    world
}

fn observing_turn() -> TurnStart {
    TurnStart {
        parts: vec![part(PromptRole::Context, "read the notes")],
        idempotency_key: Some("turn-1".into()),
        ..TurnStart::default()
    }
}

#[tokio::test]
async fn agent_47_a_resumed_request_records_its_destinations_gap_once() {
    let (world, session, _, whole) = never_halted(observing, observing_turn).await;
    let gaps: Vec<_> = world
        .decisions(&session)
        .into_iter()
        .filter(|decision| matches!(decision.subject, Subject::ModelRequest(_)))
        .collect();
    assert_eq!(gaps.len(), 1);
    assert_eq!(gaps[0].verdict, Verdict::Gap);
    let total: usize = whole.iter().map(|(_, events)| events.len()).sum();

    for halt in 1..total as u64 {
        let (_, _, resumed) = halted_and_resumed(observing, observing_turn, halt, &whole).await;

        assert_eq!(resumed, whole, "{halt}");
    }
}

#[tokio::test]
async fn agent_18_a_request_to_cancel_that_names_no_turn_or_run_is_refused_as_a_record() {
    for (turn, run) in [(false, true), (true, false)] {
        let mut world = World::new(profile(), vec![]);
        let session = world.open("one").await;
        world
            .harness
            .start(
                &session,
                TurnStart {
                    parts: vec![part(PromptRole::Context, "wait")],
                    ..TurnStart::default()
                },
            )
            .await
            .unwrap();
        let stored = world.store.session(&session).unwrap().unwrap();
        world
            .store
            .record(
                &session,
                vec![harness_store::NewEvent {
                    time: harness_records::Timestamp(1000),
                    turn: stored.turn.filter(|_| turn),
                    run: stored.run.filter(|_| run),
                    body: EventBody::CancelRequested(harness_records::event::CancelRequested {}),
                    labels: None,
                }],
            )
            .unwrap();
        world.store.sync().await.unwrap();
        world.restart(None);
        world.harness.restore(&session, None).await.unwrap();

        let refused = world.harness.drive(&session).await.unwrap_err();

        assert_eq!(refused.boundary, Boundary::Store, "{turn} {run}");
        assert!(world.script.seen().is_empty());
    }
}

#[tokio::test]
async fn agent_17_the_attempt_that_fails_a_run_and_the_runs_end_are_stored_together() {
    // The store has room for the attempt and none for the run's end.
    let mut world = World::new(profile(), Vec::new());
    world.restart(Some(3));
    world.script.push([fails(Class::gateway(), false)]);
    let session = world.open("one").await;
    world
        .harness
        .start(
            &session,
            TurnStart {
                parts: vec![part(PromptRole::Context, "go")],
                ..TurnStart::default()
            },
        )
        .await
        .unwrap();
    world.harness.drive(&session).await.unwrap_err();

    world.restart(None);
    assert_eq!(world.events(&session).len(), 2);
    world.script.push([fails(Class::gateway(), false)]);
    world.harness.restore(&session, None).await.unwrap();
    let report = world.harness.drive(&session).await.unwrap();

    let RunOutcome::Failed { failure } = report.outcome else {
        panic!("the run did not fail");
    };
    assert_eq!(failure.message, "The gateway failed.");
    assert_eq!(world.events(&session).len(), 4);
}

#[tokio::test]
async fn sleep_after_cross_process_restore_preserves_remaining_active_budget_while_pre_restore_wall_time_counts()
 {
    // 1. Sleep between cross-process `restore` and `drive` must NOT expire the
    //    recovered run once the wall-clock debit has been taken at recovery.
    let mut prof = profile();
    prof.limits.elapsed_ms = 500;
    let mut world = World::new(prof.clone(), Vec::new());
    world.script.push([says("recovered after sleep")]);
    let session = world.open("sleep-after-restore").await;
    world
        .harness
        .start(
            &session,
            TurnStart {
                parts: vec![part(PromptRole::Context, "go")],
                ..TurnStart::default()
            },
        )
        .await
        .unwrap();
    world.clock.advance(50);
    world.restart(None);
    assert_eq!(
        world.harness.restore(&session, None).await.unwrap(),
        SessionStatus::Open
    );
    // 20-minute wall-only sleep after recovery leaves 450 ms of active budget.
    world.clock.advance_wall(1_200_000);
    let report = world.harness.drive(&session).await.unwrap();
    assert!(
        matches!(report.outcome, RunOutcome::Completed { .. }),
        "unexpected outcome: {:?}",
        report.outcome
    );
    assert_eq!(world.script.seen().len(), 1);

    // 2. Control: wall-clock time spent BEFORE cross-process recovery still
    //    counts against `elapsed_ms`, expiring the run without a model request.
    let mut expired = World::new(prof, Vec::new());
    expired.script.push([says("never sent")]);
    let expired_session = expired.open("expired-before-restore").await;
    expired
        .harness
        .start(
            &expired_session,
            TurnStart {
                parts: vec![part(PromptRole::Context, "go")],
                ..TurnStart::default()
            },
        )
        .await
        .unwrap();
    expired.clock.advance_wall(600);
    expired.restart(None);
    assert_eq!(
        expired
            .harness
            .restore(&expired_session, None)
            .await
            .unwrap(),
        SessionStatus::Open
    );
    let report = expired.harness.drive(&expired_session).await.unwrap();
    let RunOutcome::Failed { failure } = report.outcome else {
        panic!("expected ElapsedTime failure, got {:?}", report.outcome);
    };
    assert_eq!(failure.limit, Some(LimitName::ElapsedTime));
    assert!(expired.script.seen().is_empty());
}
