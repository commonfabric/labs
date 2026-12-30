use std::sync::mpsc;

use commonfabric_core_exec::space_instance::{SpaceVerb, Subject};
use commonfabric_core_identity::SigningKey;
use futures_util::poll;

use super::*;
use crate::{
    directory::{
        DeliveryQueue, Directory,
        routing::tests::{
            AuthorityCase, NEWEST_NOTES as NOTES, administer, connect, connect_as, create_space,
            grant_role, install_setter, install_with_event, send_event, setter_message,
        },
    },
    lifecycle::{Deployment, Lease},
    protocol::{ServerMessage, ViewWindow},
};

struct Session {
    lease: Lease,
    peer: Arc<Peer>,
    inbox: DeliveryQueue,
}

/// A space with one instance, its owner and somebody who can read it. Each view
/// that is read once leaves the turn of the space.
struct Fixture {
    directory: Directory,
    _files: tempfile::TempDir,
    host: Deployment,
    space: SpaceId,
    instance: SpaceId,
    handler: u32,
    view: u32,
    events: u32,
    owner: Session,
    reader: Session,
}

/// The seed of the key with which the owner signs.
const OWNER: u8 = 2;

fn fixture() -> HostResult<Fixture> {
    let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
    let session = |(lease, peer, inbox)| Session { lease, peer, inbox };
    let owner = session(connect(&host));
    let reader = session(connect_as(&host, AuthorityCase::Direct, 5));
    let files = tempfile::tempdir()?;
    let policy = CreationPolicy {
        default: Some(1),
        reads_outside: true,
        ..Default::default()
    };
    let directory = Directory::open(files.path(), policy)?;
    let (space, _) = create_space(&directory, &owner.peer)?;
    let (instance, handler, view) = {
        let shared = &directory.shared;
        let mut turn = shared.available(space).unwrap();
        turn.slot.wake(shared, space)?;
        let live = turn.slot.live.as_mut().unwrap();
        // Each pause tests the same size of view. Growing it on every save
        // would add more places to pause than the test has passed.
        let notes = NOTES.replace(
            "for (const at",
            "for (const note of s.notes) s.notes.remove(note); for (const at",
        );
        let (instance, handler, view, _) = install_setter(live, &owner.peer, &notes)?;
        grant_role(live, &owner.peer, OWNER, &reader.peer, Role::Reader)?;
        // The fixture wrote its rows outside the sequencer.
        turn.slot.live = None;
        (instance, handler, view)
    };
    let mut fixture = Fixture {
        directory,
        _files: files,
        host,
        space,
        instance,
        handler,
        view,
        events: 0,
        owner,
        reader,
    };
    fixture.save()?;
    Ok(fixture)
}

impl Fixture {
    /// Runs `act` in the turn of the space. It fails if a read holds the turn.
    fn in_turn<T>(&self, act: impl FnOnce(&mut Live) -> HostResult<T>) -> HostResult<T> {
        let shared = &self.directory.shared;
        let mut turn = shared.available(self.space).expect("nobody has the turn");
        turn.slot.wake(shared, self.space)?;
        let done = act(turn.slot.live.as_mut().unwrap())?;
        turn.slot
            .update(|live| live.advance_image(&shared.policy))?;
        Ok(done)
    }

    fn save(&mut self) -> HostResult<()> {
        self.events += 1;
        let shared = &self.directory.shared;
        let mut turn = shared.available(self.space).expect("nobody has the turn");
        turn.slot.wake(shared, self.space)?;
        let event = crate::protocol::EventMessage {
            instance: self.instance.to_vec(),
            handler: self.handler,
            client_event_id: self.events.to_le_bytes().repeat(8),
            ..setter_message(0, "note")
        };
        let Session { peer, inbox, .. } = &mut self.owner;
        assert!(send_event(shared, &mut turn, peer, inbox, event)?);
        Ok(())
    }

    fn give(&self, role: Option<Role>) -> HostResult<()> {
        let subject = Subject::Principal(self.reader.peer.session.principal);
        let verb = match role {
            Some(role) => SpaceVerb::Grant(subject, role),
            None => SpaceVerb::Revoke(subject),
        };
        self.in_turn(|live| administer(live, &self.owner.peer, OWNER, verb))
    }

    fn serve(&self, admission: Admission) -> HostResult<()> {
        let shared = &self.directory.shared;
        let mut turn = shared.available(self.space).expect("nobody has the turn");
        turn.slot.wake(shared, self.space)?;
        let request = Request::View(
            ClientMessage::Subscribe(SubscribeMessage {
                sub_id: 1,
                request_id: 1,
                space: self.space.to_vec(),
                instance: self.instance.to_vec(),
                view: self.view,
                parameters: vec![],
                window: ViewWindow {
                    cursor: vec![],
                    count: 1000,
                },
                held_plan_hashes: vec![],
                positions: None,
                include_changes: false,
                session_values: vec![],
            }),
            ReadOptions {
                once: true,
                ..Default::default()
            },
        );
        shared.serve(
            &mut turn.slot,
            &self.reader.peer,
            request,
            Default::default(),
            Default::default(),
            admission,
            &mut false,
        )
    }

    /// The only answer that the reader has got, if there is one.
    fn answer(&mut self) -> Option<Vec<u8>> {
        let answer = self.reader.inbox.try_recv().ok()?.0.to_vec();
        assert!(self.reader.inbox.try_recv().is_err(), "one answer");
        Some(answer)
    }

    /// The view as the space shows it when it is read in the turn.
    fn in_the_turn(&mut self) -> HostResult<Vec<u8>> {
        self.serve(Default::default())?;
        let whole = self.answer().expect("an answer");
        assert!(rows(&whole).is_some_and(|bytes| bytes > 4 * 32));
        Ok(whole)
    }

    /// Reads the view outside the turn. `evaluate` has each copy of the space.
    /// Returns how many there were, and the answer.
    fn outside(
        &mut self,
        mut evaluate: impl FnMut(&mut Self, Next) -> HostResult<Option<Resumed>>,
    ) -> HostResult<(usize, Option<Vec<u8>>)> {
        let next = Handoff::default();
        let begin = Admission::resumed(None, Outside::new(next.clone()));
        self.serve(begin)?;
        let mut copies = 0;
        while let Some(step) = next.take() {
            assert!(matches!(step.work, Work::Evaluate(_)), "a place is free");
            assert!(self.answer().is_none(), "the copy comes before the answer");
            copies += 1;
            let Some(resumed) = evaluate(self, step)? else {
                break;
            };
            let (_, admission) = resumed.admission(next.clone());
            self.serve(admission)?;
        }
        Ok((copies, self.answer()))
    }

    fn evaluate(&self, step: Next) -> Option<Resumed> {
        step.evaluate(&self.directory.shared, &self.reader.peer)
    }
}

/// How many bytes of rows an answer has, or nothing if it is no view.
fn rows(answer: &[u8]) -> Option<usize> {
    match ServerMessage::decode(answer) {
        Ok(ServerMessage::First(first)) => Some(first.rows.len()),
        _ => None,
    }
}

/// Stops the first evaluation at each question that it asks, one after the
/// other, and runs `change` there. `check` gets the view as it was at the start, how many
/// copies there were and the answer.
fn stop_everywhere(
    mut change: impl FnMut(&mut Fixture) -> HostResult<()>,
    mut check: impl FnMut(&mut Fixture, Vec<u8>, usize, Vec<u8>) -> HostResult<()>,
) -> HostResult<()> {
    let mut fixture = fixture()?;
    for questions in 0.. {
        let before = fixture.in_the_turn()?;
        let (mut stopped_once, mut finished) = (false, false);
        let (copies, answer) = fixture.outside(|fixture, mut step| {
            if std::mem::replace(&mut stopped_once, true) {
                return Ok(fixture.evaluate(step));
            }
            let (reached, stopped) = mpsc::channel();
            let (go_on, wait) = mpsc::channel::<()>();
            step.left = Some(Left::paused(questions, reached.clone(), wait));
            let shared = fixture.directory.shared.clone();
            let peer = fixture.reader.peer.clone();
            let done = Arc::new(AtomicBool::new(false));
            let evaluation = std::thread::spawn({
                let done = done.clone();
                move || {
                    let resumed = step.evaluate(&shared, &peer);
                    done.store(true, Ordering::Release);
                    let _ = reached.send(());
                    resumed
                }
            });
            stopped.recv()?;
            finished = done.load(Ordering::Acquire);
            let changed = change(fixture);
            drop(go_on);
            let resumed = evaluation.join().expect("the evaluation ends");
            changed.map(|()| resumed)
        })?;
        let answer = answer.expect("an answer");
        check(&mut fixture, before, copies, answer)?;
        if finished {
            assert!(questions > 3, "the read asked {questions} times");
            break;
        }
    }
    Ok(())
}

/// The work log belongs to the process. Run the read alone so that its two
/// attempts are the only subscriptions in the log.
#[test]
fn a_read_counts_the_rows_of_each_copy_even_when_the_role_changes() -> HostResult<()> {
    const CHILD: &str = "CF_TEST_COPIED_READ_WORK";
    if std::env::var_os(CHILD).is_some() {
        let mut fixture = fixture()?;
        let mut first = true;
        let (copies, answer) = fixture.outside(|fixture, step| {
            let resumed = fixture.evaluate(step);
            if std::mem::take(&mut first) {
                fixture.give(Some(Role::Writer))?;
            }
            Ok(resumed)
        })?;
        assert_eq!(copies, 2);
        assert!(rows(&answer.unwrap()).is_some());
        return Ok(());
    }
    let files = tempfile::tempdir()?;
    let log = files.path().join("work.jsonl");
    let name = std::thread::current().name().unwrap().to_owned();
    let output = std::process::Command::new(std::env::current_exe()?)
        .args(["--exact", &name, "--nocapture"])
        .env("CF_WORK_LOG", &log)
        .env(CHILD, "1")
        .output()?;
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let records = std::fs::read_to_string(log)?;
    let mut attempts = 0;
    for line in records.lines() {
        let work: serde_json::Value = serde_json::from_str(line)?;
        if work["request"] == "subscribe" && work["projections"].as_u64().unwrap() > 0 {
            assert!(work["rows_read"].as_u64().unwrap() > 0, "{line}");
            attempts += 1;
        }
    }
    assert_eq!(attempts, 2, "{records}");
    Ok(())
}

/// The view is the one of the start, wherever its evaluation is when somebody
/// saves. The save does not wait for it.
#[test]
fn a_save_commits_beside_a_view_and_does_not_reach_it() -> HostResult<()> {
    stop_everywhere(Fixture::save, |fixture, before, copies, answer| {
        assert_eq!((copies, answer == before), (1, true));
        assert_ne!(fixture.in_the_turn()?, before);
        Ok(())
    })
}

#[test]
fn a_reader_who_is_removed_during_the_evaluation_gets_nothing() -> HostResult<()> {
    stop_everywhere(
        |fixture| fixture.give(None),
        |fixture, _, copies, answer| {
            assert_eq!((copies, rows(&answer)), (1, None));
            fixture.give(Some(Role::Reader))
        },
    )
}

#[test]
fn a_view_is_evaluated_again_when_the_role_of_its_reader_changes() -> HostResult<()> {
    stop_everywhere(
        |fixture| fixture.give(Some(Role::Writer)),
        |fixture, _, copies, answer| {
            assert_eq!(copies, 2);
            assert_eq!(answer, fixture.in_the_turn()?);
            fixture.give(Some(Role::Reader))
        },
    )
}

/// The space changes its code, which can bring other policies.
#[test]
fn a_view_is_evaluated_again_when_a_pattern_is_installed() -> HostResult<()> {
    let mut fixture = fixture()?;
    let mut installed = false;
    let (copies, answer) = fixture.outside(|fixture, step| {
        if !std::mem::replace(&mut installed, true) {
            fixture.in_turn(|live| {
                let other = NOTES.replace("const Notes =", "const Archive =");
                install_with_event(live, &fixture.owner.peer, &other, 34).map(drop)
            })?;
        }
        Ok(fixture.evaluate(step))
    })?;
    assert_eq!((copies, answer), (2, Some(fixture.in_the_turn()?)));
    Ok(())
}

/// What the test changes in the result of an evaluation, or around it.
type Loss = fn(&mut Fixture, &mut Evaluated) -> HostResult<()>;

#[test]
fn a_result_is_dropped_for_each_right_that_is_lost_before_the_turn() -> HostResult<()> {
    let losses: [(&str, Loss); 6] = [
        (
            "a row has a label that the reader cannot see",
            |fixture, evaluated| {
                let owner =
                    crate::exec_core::principal_labels(fixture.owner.peer.session.principal);
                let class =
                    fixture.in_turn(|live| Ok(live.core.admin_class(owner[0].clone()).unwrap()))?;
                evaluated.later.as_mut().unwrap().classes.insert(class);
                Ok(())
            },
        ),
        ("a row went to somebody else", |_, evaluated| {
            evaluated.later.as_mut().unwrap().moved = true;
            Ok(())
        }),
        (
            "the instance stores a roster that changed",
            |fixture, evaluated| {
                evaluated
                    .rights
                    .roles
                    .insert(fixture.instance, Default::default());
                evaluated
                    .later
                    .as_mut()
                    .unwrap()
                    .owners
                    .insert(fixture.instance);
                Ok(())
            },
        ),
        ("the log lacks a commit", |_, evaluated| {
            evaluated.later = None;
            Ok(())
        }),
        ("a time limit has passed", |_, evaluated| {
            let (demand, _) = evaluated.found.demand.as_mut().unwrap();
            demand.application.as_mut().unwrap().expiry = application::ProviderExpiry(Some(1));
            Ok(())
        }),
        ("the space was restored", |_, evaluated| {
            evaluated.restores.0 += 1;
            Ok(())
        }),
    ];
    for (name, lose) in losses {
        let mut fixture = fixture()?;
        let mut lost = false;
        let (copies, answer) = fixture.outside(|fixture, step| {
            let mut resumed = fixture.evaluate(step);
            if !std::mem::replace(&mut lost, true) {
                let Some(Resumed {
                    stage: Stage::Evaluated(evaluated),
                    ..
                }) = &mut resumed
                else {
                    panic!("{name}: the view was evaluated");
                };
                lose(fixture, evaluated)?;
            }
            Ok(resumed)
        })?;
        assert_eq!(copies, 2, "{name}");
        assert_eq!(answer, Some(fixture.in_the_turn()?), "{name}");
    }
    Ok(())
}

/// A label that the reader can see takes nothing away.
#[test]
fn a_result_stays_when_a_row_has_another_label_that_the_reader_can_see() -> HostResult<()> {
    let mut fixture = fixture()?;
    let before = fixture.in_the_turn()?;
    let (copies, answer) = fixture.outside(|fixture, step| {
        let mut resumed = fixture.evaluate(step);
        if let Some(Resumed {
            stage: Stage::Evaluated(evaluated),
            ..
        }) = &mut resumed
        {
            evaluated.later.as_mut().unwrap().classes.insert(0);
        }
        Ok(resumed)
    })?;
    assert_eq!((copies, answer), (1, Some(before)));
    Ok(())
}

#[test]
fn a_session_that_ends_during_the_evaluation_gets_nothing() -> HostResult<()> {
    let mut fixture = fixture()?;
    let (_, answer) = fixture.outside(|fixture, step| {
        let resumed = fixture.evaluate(step);
        let ended = connect_as(&fixture.host, AuthorityCase::Direct, 6).0;
        drop(std::mem::replace(&mut fixture.reader.lease, ended));
        assert!(!fixture.reader.peer.active());
        Ok(resumed)
    })?;
    assert_eq!(answer.as_deref().and_then(rows), None);
    Ok(())
}

#[test]
fn a_view_whose_rights_change_each_time_is_busy() -> HostResult<()> {
    let mut fixture = fixture()?;
    let mut role = Role::Reader;
    let (copies, answer) = fixture.outside(|fixture, step| {
        role = if role == Role::Reader {
            Role::Writer
        } else {
            Role::Reader
        };
        fixture.give(Some(role))?;
        Ok(fixture.evaluate(step))
    })?;
    assert_eq!(copies, usize::from(RESTARTS) + 1);
    let answer = answer.expect("an answer");
    assert_eq!(rows(&answer), None);
    let ServerMessage::Refusal(refused) = ServerMessage::decode(&answer)? else {
        panic!("expected a refusal")
    };
    assert!(matches!(
        refused.reason,
        crate::protocol::Refusal::Busy { .. }
    ));
    Ok(())
}

/// A view can show the current second and take longer than that.
#[test]
fn a_view_that_expires_during_each_evaluation_is_evaluated_in_the_turn() -> HostResult<()> {
    let mut fixture = fixture()?;
    let before = fixture.in_the_turn()?;
    let (copies, answer) = fixture.outside(|fixture, step| {
        let mut resumed = fixture.evaluate(step);
        if let Some(Resumed {
            stage: Stage::Evaluated(evaluated),
            ..
        }) = &mut resumed
        {
            let (demand, _) = evaluated.found.demand.as_mut().unwrap();
            demand.application.as_mut().unwrap().expiry = application::ProviderExpiry(Some(1));
        }
        Ok(resumed)
    })?;
    assert_eq!(copies, usize::from(RESTARTS) + 1);
    assert_eq!(answer, Some(before));
    Ok(())
}

/// A copy can lack what a view needs, and a commit can end it.
#[test]
fn a_view_that_a_copy_cannot_show_is_evaluated_in_the_turn() -> HostResult<()> {
    let mut fixture = fixture()?;
    let before = fixture.in_the_turn()?;
    let stops: [fn(&Copied); 2] = [
        |copied| copied.refuse(Refused::Missing("something")),
        |copied| copied.end(),
    ];
    for stop in stops {
        let (copies, answer) = fixture.outside(|fixture, step| {
            let Work::Evaluate(copy) = &step.work else {
                panic!("a copy")
            };
            stop(&copy.copied);
            let resumed = fixture.evaluate(step);
            assert!(matches!(
                &resumed,
                Some(Resumed {
                    stage: Stage::InTurn,
                    ..
                })
            ));
            Ok(resumed)
        })?;
        assert_eq!((copies, answer.as_ref()), (1, Some(&before)));
    }
    Ok(())
}

#[test]
fn a_view_that_nobody_waits_for_ends_outside_the_turn() -> HostResult<()> {
    let mut fixture = fixture()?;
    let (copies, answer) = fixture.outside(|fixture, mut step| {
        let left = Left::default();
        left.set();
        step.left = Some(left);
        let resumed = fixture.evaluate(step);
        assert!(resumed.is_none());
        Ok(resumed)
    })?;
    assert_eq!((copies, answer), (1, None));
    let places = &fixture.directory.shared.places;
    assert!(
        places.try_take(fixture.space).is_some(),
        "the place is free"
    );
    Ok(())
}

/// What a view loads outside the turn stays in its copy, and the space goes on
/// when the copy is gone.
#[test]
fn a_space_goes_on_when_a_copy_of_it_is_dropped() -> HostResult<()> {
    let mut fixture = fixture()?;
    let (_, answer) = fixture.outside(|_, step| {
        drop(step);
        Ok(None)
    })?;
    assert_eq!(answer, None);
    let before = fixture.in_the_turn()?;
    fixture.save()?;
    assert_ne!(fixture.in_the_turn()?, before);
    let shared = &fixture.directory.shared;
    let mut turn = shared.available(fixture.space).unwrap();
    let idle = Duration::ZERO;
    turn.slot
        .park_idle(idle, &shared.catalog, &shared.homes, fixture.space)?;
    assert!(turn.slot.live.is_none(), "the space can close");
    Ok(())
}

/// Two threads serve requests, so that one space can have a copy.
#[tokio::test]
async fn spaces_that_wait_for_a_copy_take_turns() {
    let single = Places::new(1);
    assert!(!single.enabled());
    assert!(single.take([1; 32]).await.is_none());
    let places = Places::new(2);
    let [a, b, c] = [[1; 32], [2; 32], [3; 32]];
    let first = places.try_take(a).expect("a free place");
    assert!(places.try_take(b).is_none());
    let mut waiting: Vec<_> = [b, b, c, b, a]
        .into_iter()
        .map(|space| Box::pin(places.take(space)))
        .collect();
    for request in &mut waiting {
        assert!(poll!(request).is_pending());
    }
    // The second request of `b` gives up.
    drop(waiting.remove(1));
    let mut place = Some(first);
    let mut order = vec![];
    while !waiting.is_empty() {
        assert!(places.try_take([4; 32]).is_none(), "others came first");
        drop(place.take());
        let mut next = None;
        for (index, request) in waiting.iter_mut().enumerate() {
            if let std::task::Poll::Ready(taken) = poll!(request) {
                assert!(next.is_none(), "one place");
                next = Some((index, taken.expect("a place")));
            }
        }
        let (index, taken) = next.expect("the place goes to the next request");
        drop(waiting.remove(index));
        order.push(taken.space);
        place = Some(taken);
    }
    assert_eq!(order, [b, c, a, b]);
    drop(place);
    assert!(places.try_take(a).is_some());
}

/// A place that nobody takes any more goes to the next request.
#[tokio::test]
async fn a_place_passes_a_request_that_is_gone() {
    let places = Places::new(4);
    let [a, b] = [[1; 32], [2; 32]];
    let first = places.try_take(a).expect("a free place");
    assert!(places.try_take(a).is_none(), "one copy of each space");
    let mut gone = Box::pin(places.take(a));
    let mut next = Box::pin(places.take(a));
    assert!(poll!(&mut gone).is_pending());
    assert!(poll!(&mut next).is_pending());
    let other = places
        .take(b)
        .await
        .expect("another space has its own place");
    drop(first);
    drop(gone);
    assert!(next.await.is_some());
    drop(other);
}
