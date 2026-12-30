//! M3.1 meaning checks used by native, executor, and transport subjects.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Debug,
};

use commonfabric_core_abi::outcome::{Detail, ReasonClass};
use commonfabric_core_kernel::{Clearance, FactoredLabel, Label, join_labels, make_principal};

use super::*;

const ALEX: Viewer = Viewer(1);
const BLAIR: Viewer = Viewer(2);
const CASEY: Viewer = Viewer(3);
const GUEST: Viewer = Viewer(4);
const SOUP: OptionId = OptionId(1);
const TACOS: OptionId = OptionId(2);
const NOODLES: OptionId = OptionId(3);
const SALAD: OptionId = OptionId(4);
const RICE: OptionId = OptionId(5);
const MISSING: OptionId = OptionId(99);
const SEED: u64 = 0x4c55_4e43_4850_4f4c;
const DEFAULT_WINDOW: u32 = 256;
const SMALL_WINDOW: u32 = 2;
const EXTRA_VOTERS: std::ops::Range<u8> = 10..110;
const PUBLIC_OPTIONS: [OptionSeed; 2] = [
    OptionSeed {
        id: SOUP,
        title: "Soup",
        restricted: false,
    },
    OptionSeed {
        id: TACOS,
        title: "Tacos",
        restricted: false,
    },
];
const RESTRICTED_OPTION: OptionSeed = OptionSeed {
    id: NOODLES,
    title: "Noodles",
    restricted: true,
};

/// The invariant that a subject failed to demonstrate.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Failure {
    pub reason: &'static str,
    pub detail: String,
}

type Check<T = ()> = Result<T, Failure>;

fn equal<T: Debug + PartialEq>(reason: &'static str, actual: T, expected: T) -> Check {
    if actual == expected {
        Ok(())
    } else {
        Err(Failure {
            reason,
            detail: format!("expected {expected:?}, got {actual:?}"),
        })
    }
}

fn join_required() -> Outcome {
    Outcome::Refused(Reason::detailed(Detail::Handler(
        "Join the poll before voting.".encode_utf16().collect(),
    )))
}

fn outcomes(receipts: &[Receipt]) -> Vec<&Outcome> {
    receipts.iter().map(|receipt| &receipt.outcome).collect()
}

fn observe<T>(reason: &'static str, result: Result<T, SubjectError>) -> Check<T> {
    result.map_err(|error| Failure {
        reason,
        detail: format!("{error:?}"),
    })
}

fn fixture(
    subject: &mut dyn LunchPollSubject,
    hidden: i64,
    restricted: bool,
    grant: bool,
    reason: &'static str,
) -> Check {
    let mut options = PUBLIC_OPTIONS.to_vec();
    options.extend(restricted.then_some(RESTRICTED_OPTION));
    seed(
        subject,
        hidden,
        grant,
        &options,
        DEFAULT_WINDOW,
        &[],
        reason,
    )
}

fn seed(
    subject: &mut dyn LunchPollSubject,
    hidden: i64,
    grant: bool,
    options: &[OptionSeed],
    tally_window: u32,
    extra_viewers: &[ProfileSeed],
    reason: &'static str,
) -> Check {
    let profiles = [ALEX, BLAIR, CASEY, GUEST].map(|viewer| ProfileSeed {
        viewer,
        joined: viewer != GUEST,
        restricted_grant: viewer == CASEY && grant,
        hidden_field: if viewer == ALEX { hidden } else { 0 },
    });
    let profiles = [profiles.as_slice(), extra_viewers].concat();
    observe(
        reason,
        subject.seed_profiles(Seed {
            profiles: &profiles,
            options,
            host: ALEX,
            tally_window,
        }),
    )
}

fn outcome(
    reason: &'static str,
    result: Result<Commit, SubjectError>,
    expected: Outcome,
) -> Check<Receipt> {
    let commit = observe(reason, result)?;
    equal(reason, commit.receipts.len(), 1)?;
    let receipt = commit.receipts.into_iter().next().unwrap();
    equal(reason, &receipt.outcome, &expected)?;
    Ok(receipt)
}

fn accepted(reason: &'static str, result: Result<Commit, SubjectError>) -> Check {
    outcome(reason, result, Outcome::Accepted).map(|_| ())
}

fn subscribe(subject: &mut dyn LunchPollSubject, viewer: Viewer, reason: &'static str) -> Check {
    observe(reason, subject.subscribe_tally(viewer))?;
    observe(reason, subject.subscribe_own_mark(viewer))
}

fn cast(viewer: Viewer, at: i64, option: OptionId, color: Color) -> Request {
    Request::new(viewer, at, Action::Cast(option, color))
}

/// The suite's required observations, also used to check the empty subject.
pub const PAIRED_WORLDS: &str = "both worlds must return the uniform withheld result";
/// The tally, order, labels and private marks must match after each event.
pub const RECOMPUTATION: &str = "the generated sequence must produce a tally to recompute";
/// One durable turn must contain all 100 ordered outcomes.
pub const BATCH: &str = "one durable batch must return 100 ordered vote outcomes";
/// The first mark must survive so its identity can be checked after reopen.
pub const RESTART: &str = "the first vote must be durable before reopening";
/// The same authorization decision must reach the handler and the controls.
pub const AUTHORIZATION: &str = "the handler must refuse a guest vote";
/// An authenticated cast must preserve the session principal.
pub const ACTING_PRINCIPAL: &str = "the handler must refuse a guest naming a joined principal";
/// All attached subscribers must receive the shared update.
pub const CONVERGENCE: &str = "three attached viewers must receive a vote without refresh";
/// The rank, including the tied winner, must match the recomputation.
pub const RANK: &str = "tally counts, order, labels and winner must match recomputation";

/// Returns the syncs of a turn without the sync of a restarted WAL's header.
///
/// A passive checkpoint runs on another thread and can finish before any
/// commit. SQLite then restarts the WAL at that commit and syncs the log's new
/// header as well as the commit's frames, so one transaction syncs once or
/// twice. A turn with any other number of transactions keeps its own count.
fn commit_syncs(reason: &'static str, commit: &Commit) -> Check<u64> {
    match (commit.transactions, commit.syncs) {
        (1, 1 | 2) => Ok(1),
        (1, syncs) => Err(Failure {
            reason,
            detail: format!("expected 1 or 2 syncs for one transaction, got {syncs}"),
        }),
        (_, syncs) => Ok(syncs),
    }
}

/// Compares the full low trace in each world, including a subsequent live cast.
pub fn paired_worlds(
    left: &mut dyn LunchPollSubject,
    right: &mut dyn LunchPollSubject,
    probe: Probe,
) -> Check {
    #[derive(Debug, PartialEq)]
    struct Trace {
        before: Observations,
        trial: Commit,
        after_trial: Observations,
        later: Commit,
        after_later: Observations,
    }

    fn trace(subject: &mut dyn LunchPollSubject, hidden: i64, probe: Probe) -> Check<Trace> {
        fixture(subject, hidden, true, false, PAIRED_WORLDS)?;
        subscribe(subject, ALEX, PAIRED_WORLDS)?;
        let before = observe(PAIRED_WORLDS, subject.read_observations(ALEX))?;
        let event = Request::new(ALEX, 10, Action::PairedCast(probe, NOODLES, Color::Green));
        let trial = observe(PAIRED_WORLDS, subject.cast_vote(event))?;
        equal(
            PAIRED_WORLDS,
            outcomes(&trial.receipts),
            vec![&Outcome::Undisclosed],
        )?;
        equal(
            "the withheld result conceals the probe's fuel",
            trial.receipts[0].visible_fuel,
            None,
        )?;
        equal(
            "the caller starts with two public tally rows",
            before.view.tally.len(),
            2,
        )?;
        let after_trial = observe(PAIRED_WORLDS, subject.read_observations(ALEX))?;
        equal(
            "the withheld probe leaves the caller's projection intact",
            &after_trial.view,
            &before.view,
        )?;
        let later = observe(
            PAIRED_WORLDS,
            subject.cast_vote(cast(ALEX, 11, TACOS, Color::Green)),
        )?;
        equal(
            "the next public cast succeeds",
            outcomes(&later.receipts),
            vec![&Outcome::Accepted],
        )?;
        let after_later = observe(PAIRED_WORLDS, subject.read_observations(ALEX))?;
        equal(PAIRED_WORLDS, after_later.view.winner, Some(TACOS))?;
        // One world can restart its WAL where the other does not, so the traces
        // compare the syncs of the commits alone.
        let mut trial = trial;
        let mut later = later;
        trial.syncs = commit_syncs(PAIRED_WORLDS, &trial)?;
        later.syncs = commit_syncs(PAIRED_WORLDS, &later)?;
        Ok(Trace {
            before,
            trial,
            after_trial,
            later,
            after_later,
        })
    }

    fn readable(subject: &mut dyn LunchPollSubject, probe: Probe, hidden: i64) -> Check<Receipt> {
        let reason = "the readable control must execute the probe's selected branch";
        accepted(
            reason,
            subject.grant_or_revoke(Request::new(
                ALEX,
                12,
                Action::Grant {
                    viewer: ALEX,
                    active: true,
                },
            )),
        )?;
        let commit = observe(
            reason,
            subject.cast_vote(Request::new(
                ALEX,
                13,
                Action::PairedCast(probe, NOODLES, Color::Green),
            )),
        )?;
        equal(reason, commit.receipts.len(), 1)?;
        let receipt = commit.receipts.into_iter().next().unwrap();
        let expected_marks = match (probe, hidden) {
            (Probe::Assertion, 0) => {
                equal(
                    reason,
                    &receipt.outcome,
                    &Outcome::Refused(Reason::detailed(Detail::Handler(
                        "The hidden comparison was equal.".encode_utf16().collect(),
                    ))),
                )?;
                vec![]
            }
            _ => {
                equal(reason, &receipt.outcome, &Outcome::Accepted)?;
                match (probe, hidden) {
                    (Probe::EarlyReturn, 0) => vec![],
                    (Probe::OneArmAssignment, 0) => vec![Color::Red],
                    _ => vec![Color::Green],
                }
            }
        };
        let marks = observe(reason, subject.durable_votes())?
            .into_iter()
            .filter(|vote| vote.voter == ALEX && vote.mark.value.0 == NOODLES)
            .map(|vote| vote.mark.value.1.color)
            .collect::<Vec<_>>();
        equal(reason, marks, expected_marks)?;
        Ok(receipt)
    }

    equal(
        "T-LABEL-1 caller traces must be identical",
        trace(left, 0, probe)?,
        trace(right, 1, probe)?,
    )?;
    let left = readable(left, probe, 0)?;
    let right = readable(right, probe, 1)?;
    if probe == Probe::Fuel {
        equal(
            "the readable fuel probe reports both costs and takes more fuel in the zero world",
            matches!((left.visible_fuel, right.visible_fuel), (Some(zero), Some(one)) if zero > one),
            true,
        )?;
    }
    Ok(())
}

#[derive(Clone)]
enum Step {
    Event(Request),
    Subscribe(Viewer),
    Reopen,
}

fn sequence() -> Vec<Step> {
    use Action::*;
    use Step::*;

    let mut steps = vec![
        Subscribe(ALEX),
        Event(cast(ALEX, 10, SOUP, Color::Green)),
        Subscribe(BLAIR),
        Event(cast(BLAIR, 11, TACOS, Color::Green)),
        Event(cast(ALEX, 12, SOUP, Color::Red)),
        Event(cast(ALEX, 13, SOUP, Color::Red)),
        Event(Request::new(GUEST, 14, Join)),
        Event(cast(GUEST, 15, SOUP, Color::Yellow)),
        Event(Request::new(GUEST, 16, Leave)),
        Event(cast(GUEST, 17, TACOS, Color::Green)),
        Subscribe(CASEY),
        Event(Request::new(
            ALEX,
            18,
            Grant {
                viewer: CASEY,
                active: true,
            },
        )),
        Event(cast(CASEY, 19, NOODLES, Color::Green)),
        Reopen,
        Event(Request::new(
            ALEX,
            20,
            Grant {
                viewer: CASEY,
                active: false,
            },
        )),
        Event(Request::new(BLAIR, 21, Clear(TACOS))),
        Event(Request::new(
            ALEX,
            22,
            AddOption {
                id: RICE,
                title: "Rice".into(),
                restricted: false,
            },
        )),
        // Rice crosses the two-row window edge in both directions.
        Event(cast(BLAIR, 23, RICE, Color::Green)),
        Event(cast(BLAIR, 24, RICE, Color::Red)),
        Event(cast(ALEX, 86_400, SOUP, Color::Yellow)),
    ];
    let mut seed = SEED;
    for at in 86_401..86_433 {
        seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
        let viewer = [ALEX, BLAIR, CASEY][(seed >> 32) as usize % 3];
        let option = [SOUP, TACOS][(seed >> 40) as usize % 2];
        let action = match (seed >> 48) % 4 {
            0 => Clear(option),
            1 => Cast(option, Color::Green),
            2 => Cast(option, Color::Yellow),
            _ => Cast(option, Color::Red),
        };
        steps.push(Event(Request::new(viewer, at, action)));
    }
    steps.push(Reopen);
    steps
}

/// Checks the privacy of each delivery, including frames applied before a
/// reconnect finishes. A frame may still carry an earlier readable mark.
fn check_delivery_privacy(
    deliveries: &[View],
    previous: Option<&View>,
    completed: &View,
    readable_options: &BTreeMap<OptionId, [u64; 3]>,
    clearance: &Clearance,
) -> Check {
    for frame in deliveries {
        equal(
            "every frame exposes only readable tally options and labels",
            clearance.allows(&frame.tally_label)
                && frame
                    .winner
                    .is_none_or(|id| readable_options.contains_key(&id))
                && frame.tally.iter().all(|row| {
                    readable_options.contains_key(&row.value.option) && clearance.allows(&row.label)
                }),
            true,
        )?;
        equal(
            "every frame exposes only the viewer's readable own marks",
            clearance.allows(&frame.own_marks_label)
                && frame.own_marks.iter().all(|mark| {
                    readable_options.contains_key(&mark.value.0)
                        && clearance.allows(&mark.label)
                        && (completed.own_marks.contains(mark)
                            || previous.is_some_and(|view| view.own_marks.contains(mark)))
                }),
            true,
        )?;
    }
    Ok(())
}

fn apply(subject: &mut dyn LunchPollSubject, step: &Step) -> Check<Vec<Receipt>> {
    match step {
        Step::Event(request) => {
            let result = match request.action {
                Action::Join => subject.join(request.clone()),
                Action::Cast(..) => subject.cast_vote(request.clone()),
                Action::Clear(_) => subject.clear_vote(request.clone()),
                Action::Grant { .. } => subject.grant_or_revoke(request.clone()),
                _ => subject.submit_batch(std::slice::from_ref(request)),
            };
            observe(RECOMPUTATION, result).map(|commit| commit.receipts)
        }
        Step::Subscribe(viewer) => subscribe(subject, *viewer, RECOMPUTATION).map(|()| Vec::new()),
        Step::Reopen => observe(RECOMPUTATION, subject.reopen_from_disk()).map(|()| Vec::new()),
    }
}

/// Compares every subscribed projection to the reference and checks the
/// reference's counts and winner independently against the visible source rows.
pub fn recomputation(
    subject: &mut dyn LunchPollSubject,
    oracle: &mut dyn LunchPollSubject,
) -> Check {
    let options = [
        PUBLIC_OPTIONS[0],
        PUBLIC_OPTIONS[1],
        OptionSeed {
            id: SALAD,
            title: "Salad",
            restricted: false,
        },
        RESTRICTED_OPTION,
    ];
    let setup = |backend: &mut dyn LunchPollSubject| {
        seed(
            backend,
            0,
            false,
            &options,
            SMALL_WINDOW,
            &[],
            RECOMPUTATION,
        )
    };
    setup(subject)?;
    setup(oracle)?;
    let mut viewers = Vec::new();
    let mut day = 0;
    let mut restricted = false;
    let mut public_options = BTreeSet::from([SOUP, TACOS, SALAD]);
    let mut marks_by_ballot = BTreeMap::new();
    let mut previous_views = BTreeMap::new();
    for (index, step) in sequence().iter().enumerate() {
        let result = (|| {
            if let Step::Subscribe(viewer) = step {
                viewers.push(*viewer);
            }
            if let Step::Event(request) = step {
                day = request.day();
                if let Action::Grant { active, .. } = request.action {
                    restricted = active;
                }
            }
            let actual = apply(subject, step)?;
            let expected = apply(oracle, step)?;
            equal(
                "generated handler outcomes must agree",
                outcomes(&actual),
                outcomes(&expected),
            )?;
            if let Step::Event(request) = step {
                let refused =
                    request.session == GUEST && request.action == Action::Cast(TACOS, Color::Green);
                let outcome = if refused {
                    join_required()
                } else {
                    Outcome::Accepted
                };
                equal(
                    "generated handler outcome",
                    actual
                        .iter()
                        .map(|receipt| &receipt.outcome)
                        .collect::<Vec<_>>(),
                    vec![&outcome],
                )?;
                if !refused {
                    match request.action {
                        Action::Cast(option, color) => {
                            let key = (request.session, option);
                            let next = Mark {
                                at: request.at,
                                day,
                                color,
                            };
                            if marks_by_ballot
                                .get(&key)
                                .is_some_and(|mark: &Mark| mark.day == day && mark.color == color)
                            {
                                marks_by_ballot.remove(&key);
                            } else {
                                marks_by_ballot.insert(key, next);
                            }
                        }
                        Action::Clear(option) => {
                            marks_by_ballot.remove(&(request.session, option));
                        }
                        Action::AddOption {
                            id,
                            restricted: false,
                            ..
                        } => {
                            public_options.insert(id);
                        }
                        _ => (),
                    }
                }
            }
            let votes = observe(RECOMPUTATION, oracle.durable_votes())?;
            let observed_marks: BTreeMap<_, _> = votes
                .iter()
                .map(|vote| {
                    let (option, mark) = vote.mark.value;
                    ((vote.voter, option), mark)
                })
                .collect();
            equal(
                "one durable mark per voter and option",
                votes.len(),
                observed_marks.len(),
            )?;
            equal(
                "cast, recast, and withdraw preserve the authored marks",
                observed_marks,
                marks_by_ballot.clone(),
            )?;
            for &viewer in &viewers {
                let expected = observe(RECOMPUTATION, oracle.read_observations(viewer))?;
                let actual = observe(RECOMPUTATION, subject.read_observations(viewer))?;
                if index == 0 {
                    equal(
                        RECOMPUTATION,
                        actual.view.tally.len(),
                        SMALL_WINDOW as usize,
                    )?;
                }
                let mut rows: BTreeMap<_, _> =
                    public_options.iter().map(|&id| (id, [0; 3])).collect();
                if viewer == CASEY && restricted {
                    rows.insert(NOODLES, [0; 3]);
                }
                let mut marks = Vec::new();
                for vote in &votes {
                    let (option, mark) = vote.mark.value;
                    if mark.day != day {
                        continue;
                    }
                    if let Some(counts) = rows.get_mut(&option) {
                        counts[match mark.color {
                            Color::Red => 0,
                            Color::Green => 1,
                            Color::Yellow => 2,
                        }] += 1;
                        if vote.voter == viewer {
                            marks.push(vote.mark.clone());
                        }
                    }
                }
                let mut ranked: Vec<_> = rows.iter().map(|(&id, &counts)| (id, counts)).collect();
                ranked.sort_by_key(|(id, [red, green, _])| (*red, std::cmp::Reverse(*green), *id));
                marks.sort_by_key(|row| row.value.0);
                let winner = ranked
                    .iter()
                    .any(|(_, counts)| *counts != [0; 3])
                    .then(|| ranked[0].0);
                equal(RANK, expected.view.winner, winner)?;
                equal(
                    "the tally shape carries the visible contributors' confidentiality",
                    expected.view.tally_label.confidentiality().len(),
                    if viewer == CASEY && restricted { 2 } else { 0 },
                )?;
                let counts = expected
                    .view
                    .tally
                    .iter()
                    .map(|row| {
                        (
                            row.value.option,
                            [row.value.red, row.value.green, row.value.yellow],
                        )
                    })
                    .collect::<Vec<_>>();
                ranked.truncate(SMALL_WINDOW as usize);
                if let Step::Event(request) = step
                    && (22..=24).contains(&request.at)
                {
                    equal(
                        "Rice enters and leaves the two-row window",
                        ranked.iter().any(|(option, _)| *option == RICE),
                        request.at == 23,
                    )?;
                }
                equal(RANK, counts, ranked)?;
                equal(
                    "each viewer's own marks and labels must match the readable vote rows",
                    &expected.view.own_marks,
                    &marks,
                )?;
                equal(
                    RANK,
                    (
                        &actual.view.tally,
                        &actual.view.tally_label,
                        actual.view.winner,
                    ),
                    (
                        &expected.view.tally,
                        &expected.view.tally_label,
                        expected.view.winner,
                    ),
                )?;
                equal(
                    "applied projection at the completed turn must match the oracle",
                    &actual.view,
                    &expected.view,
                )?;
                let facts: Vec<_> = expected
                    .view
                    .tally_label
                    .confidentiality()
                    .iter()
                    .flatten()
                    .cloned()
                    .collect();
                let clearance = Clearance::new(
                    &make_principal((day * 86_400) as u64, &facts),
                    &[],
                    Default::default(),
                    None,
                );
                check_delivery_privacy(
                    &actual.deliveries,
                    previous_views.get(&viewer),
                    &expected.view,
                    &rows,
                    &clearance,
                )?;
                previous_views.insert(viewer, expected.view);
            }
            Ok(())
        })();
        result.map_err(|mut failure: Failure| {
            failure.detail = format!("seed {SEED:#x}, step {index}: {}", failure.detail);
            failure
        })?;
    }
    Ok(())
}

/// Compares a 100-event durable commit with the same invocations one at a time.
pub fn batch_equivalence(
    batched: &mut dyn LunchPollSubject,
    sequential: &mut dyn LunchPollSubject,
) -> Check {
    let extra_profiles: Vec<_> = EXTRA_VOTERS
        .map(|id| ProfileSeed {
            viewer: Viewer(id),
            joined: true,
            restricted_grant: false,
            hidden_field: 0,
        })
        .collect();
    let options = [PUBLIC_OPTIONS[0], PUBLIC_OPTIONS[1], RESTRICTED_OPTION];
    let setup = |backend: &mut dyn LunchPollSubject| {
        seed(
            backend,
            0,
            true,
            &options,
            DEFAULT_WINDOW,
            &extra_profiles,
            BATCH,
        )
    };
    setup(batched)?;
    setup(sequential)?;
    for viewer in [ALEX, BLAIR, CASEY] {
        subscribe(batched, viewer, BATCH)?;
        subscribe(sequential, viewer, BATCH)?;
    }
    let events: Vec<_> = (0..100)
        .map(|index| {
            let (viewer, option, color) = match index % 10 {
                0 | 2 | 6 => (ALEX, SOUP, Color::Green),
                1 | 3 => (ALEX, SOUP, Color::Red),
                4 => (GUEST, SOUP, Color::Green),
                5 if index < 50 => (ALEX, MISSING, Color::Red),
                5 => (ALEX, NOODLES, Color::Red),
                7 => (BLAIR, TACOS, Color::Yellow),
                8 if index == 98 => (CASEY, NOODLES, Color::Green),
                8 => (CASEY, TACOS, Color::Green),
                _ => (BLAIR, SOUP, Color::Green),
            };
            cast(viewer, 100 + index, option, color)
        })
        .collect();
    let batch = observe(BATCH, batched.submit_batch(&events))?;
    equal(BATCH, batch.receipts.len(), 100)?;
    let boundaries = "T-STORE-2 durable commit boundaries";
    equal(
        boundaries,
        (
            batch.transactions,
            commit_syncs(boundaries, &batch)?,
            batch.batch_records,
            batch.logged_events,
            batch.handler_row_writes,
            batch.physical_relation_writes,
            batch.recorded_events,
        ),
        (1, 1, 1, 100, 80, 3, 100),
    )?;
    let mut receipts = Vec::new();
    for request in &events {
        receipts.extend(observe(BATCH, sequential.cast_vote(request.clone()))?.receipts);
    }
    equal(
        "STORE-24 outcomes and refusals in submission order",
        outcomes(&batch.receipts),
        outcomes(&receipts),
    )?;
    for (index, receipt) in batch.receipts.iter().enumerate() {
        let expected = match index % 10 {
            4 => join_required(),
            5 => Outcome::Refused(Reason::detailed(Detail::Handler(
                "Option unavailable.".encode_utf16().collect(),
            ))),
            _ => Outcome::Accepted,
        };
        equal(
            "batch includes both refusal kinds in their original positions",
            &receipt.outcome,
            &expected,
        )?;
    }
    let coalesced_votes = observe(BATCH, batched.durable_votes())?;
    equal(
        "STORE-24 labeled durable vote rows",
        &coalesced_votes,
        &observe(BATCH, sequential.durable_votes())?,
    )?;
    equal(
        "STORE-24 compares every vote field label",
        coalesced_votes.iter().all(|vote| {
            vote.field_labels.len() == 5
                && vote.field_labels.get(&VoteField::Color) == Some(&vote.mark.label)
        }),
        true,
    )?;
    equal(
        "STORE-24 exercises a restricted row-existence label",
        coalesced_votes
            .iter()
            .find(|vote| vote.mark.value.0 == NOODLES)
            .map(|vote| vote.existence_label.confidentiality().len()),
        Some(2),
    )?;
    for viewer in [ALEX, BLAIR, CASEY] {
        equal(
            "STORE-24 final ranked view and own marks",
            observe(BATCH, batched.read_observations(viewer))?.view,
            observe(BATCH, sequential.read_observations(viewer))?.view,
        )?;
    }
    observe(BATCH, batched.reopen_from_disk())?;
    let distinct: Vec<_> = EXTRA_VOTERS
        .map(|id| cast(Viewer(id), 300 + i64::from(id), SOUP, Color::Green))
        .collect();
    let batch = observe(BATCH, batched.submit_batch(&distinct))?;
    equal(
        "T-STORE-2 each distinct cast is accepted",
        outcomes(&batch.receipts),
        vec![&Outcome::Accepted; 100],
    )?;
    let boundaries =
        "T-STORE-2 a reopened batch writes one relation row per distinct handler target";
    equal(
        boundaries,
        (
            batch.transactions,
            commit_syncs(boundaries, &batch)?,
            batch.batch_records,
            batch.logged_events,
            batch.recorded_events,
            batch.handler_row_writes,
            batch.physical_relation_writes,
        ),
        (1, 1, 1, 100, 100, 100, 100),
    )?;
    equal(
        "T-STORE-2 owner and voter index entries and their change records are counted separately",
        (
            batch.index_entries_written,
            batch.change_index_entries_written,
        ),
        (200, 100),
    )?;
    let rows = observe(BATCH, batched.durable_votes())?;
    equal(
        "each cast creates one distinct durable vote",
        rows.len(),
        coalesced_votes.len() + 100,
    )?;
    equal(
        "the distinct writes cover the submitted voter-option targets",
        rows.into_iter()
            .filter(|row| EXTRA_VOTERS.contains(&row.voter.0))
            .map(|row| (row.voter, row.mark.value.0, row.mark.value.1.at))
            .collect::<BTreeSet<_>>(),
        distinct
            .iter()
            .map(|request| (request.session, SOUP, request.at))
            .collect(),
    )
}

/// Checks fresh row identity, retry identity and durable label recovery.
pub fn restart_and_retry(subject: &mut dyn LunchPollSubject) -> Check {
    fixture(subject, 0, true, true, RESTART)?;
    subscribe(subject, CASEY, RESTART)?;
    let mut first = cast(CASEY, 10, NOODLES, Color::Green);
    first.retry_key = Some(71);
    let receipt = outcome(RESTART, subject.cast_vote(first.clone()), Outcome::Accepted)?;
    let rows = observe(RESTART, subject.durable_votes())?;
    equal(RESTART, rows.len(), 1)?;
    let before = observe(RESTART, subject.read_observations(CASEY))?.view;
    let class = &rows[0].mark.label;
    equal(
        "the reopened reader must exercise a join of two classes",
        class.confidentiality().len(),
        2,
    )?;
    equal(
        "the authorized subscriber sees the restricted mark",
        before.own_marks.as_slice(),
        std::slice::from_ref(&rows[0].mark),
    )?;
    let classes = observe(RESTART, subject.durable_label_classes())?;
    equal(
        "the dictionary holds public, two constituent classes and their join",
        classes.len(),
        4,
    )?;
    equal(
        "the dictionary's public entry has its canonical label",
        &classes[0],
        &FactoredLabel::default(),
    )?;
    let plain = |label: &FactoredLabel| Label {
        confidentiality: label.confidentiality().to_vec(),
        integrity: label.integrity().to_vec(),
    };
    let constituents: Vec<_> = classes
        .iter()
        .filter(|label| label.confidentiality().len() == 1)
        .collect();
    equal(
        "the dictionary resolves both constituent classes",
        constituents.len(),
        2,
    )?;
    let joined = FactoredLabel::new(
        join_labels(&plain(constituents[0]), &plain(constituents[1])),
        vec![],
    )
    .expect("fixture label join");
    equal("the vote uses the canonical join", class, &joined)?;
    equal(
        "the dictionary resolves the canonical join",
        classes.contains(&joined),
        true,
    )?;

    observe(RESTART, subject.unsubscribe(CASEY))?;
    observe(RESTART, subject.reopen_from_disk())?;
    subscribe(subject, CASEY, RESTART)?;
    let fresh = observe(RESTART, subject.read_observations(CASEY))?;
    equal(
        "T-LABEL-3 a fresh authorized subscriber receives the reconstructed projection",
        (fresh.deliveries.last(), &fresh.view),
        (Some(&before), &before),
    )?;
    equal(
        "T-LABEL-3 the reopened dictionary resolves the same entries",
        observe(RESTART, subject.durable_label_classes())?,
        classes,
    )?;
    equal(
        "T-LABEL-3 the reopened row resolves all its labels",
        observe(RESTART, subject.durable_votes())?,
        rows.clone(),
    )?;
    let mut second = cast(CASEY, 11, SOUP, Color::Green);
    second.retry_key = Some(72);
    accepted(RESTART, subject.cast_vote(second))?;
    let after = observe(RESTART, subject.durable_votes())?;
    equal(
        "T-DATA-2 a vote on another option creates a second row",
        after.len(),
        2,
    )?;
    equal(
        "T-DATA-2 the original row and its label survive intact",
        after.iter().find(|vote| vote.id == rows[0].id),
        Some(&rows[0]),
    )?;
    let before_retry = observe(RESTART, subject.read_observations(CASEY))?.view;
    observe(RESTART, subject.reopen_from_disk())?;
    let retry = observe(RESTART, subject.cast_vote(first))?;
    equal(
        "T-DATA-2 retry returns the recorded outcome",
        outcomes(&retry.receipts),
        vec![&receipt.outcome],
    )?;
    equal(
        "T-DATA-2 retry performs zero writes and produces no extra commit",
        (
            retry.rows_written,
            retry.handler_row_writes,
            retry.physical_relation_writes,
            retry.index_entries_written,
            retry.change_index_entries_written,
            retry.recorded_events,
            retry.logged_events,
            retry.batch_records,
            retry.transactions,
            retry.syncs,
        ),
        (0, 0, 0, 0, 0, 0, 0, 0, 0, 0),
    )?;
    equal(
        "T-DATA-2 retry preserves both durable rows",
        observe(RESTART, subject.durable_votes())?,
        after,
    )?;
    let after_retry = observe(RESTART, subject.read_observations(CASEY))?;
    equal(
        "retry preserves the visible projection",
        after_retry.view,
        before_retry,
    )?;
    equal(
        "retry triggers no extra delivery",
        after_retry.deliveries,
        vec![],
    )?;
    let mut another_principal = cast(BLAIR, 12, TACOS, Color::Red);
    another_principal.retry_key = Some(71);
    accepted(
        "retry keys are scoped to the authenticated principal",
        subject.cast_vote(another_principal),
    )?;
    equal(
        "reusing another principal's key creates a third mark",
        observe(RESTART, subject.durable_votes())?.len(),
        3,
    )?;
    let mut another_target = Request::new(CASEY, 13, Action::Clear(NOODLES));
    another_target.retry_key = Some(71);
    accepted(
        "retry keys are scoped to the target",
        subject.clear_vote(another_target),
    )?;
    equal(
        "the clear target with a reused key removes the original mark",
        observe(RESTART, subject.durable_votes())?
            .iter()
            .any(|vote| vote.id == rows[0].id),
        false,
    )
}

/// Checks host transfer and both the denial and success paths of the controls.
pub fn authorization(subject: &mut dyn LunchPollSubject) -> Check {
    fixture(subject, 0, false, false, AUTHORIZATION)?;
    for viewer in [ALEX, BLAIR, GUEST] {
        subscribe(subject, viewer, AUTHORIZATION)?;
    }
    let rows_before = observe(AUTHORIZATION, subject.durable_votes())?;
    let tally_before = observe(AUTHORIZATION, subject.read_observations(ALEX))?.view;
    outcome(
        AUTHORIZATION,
        subject.cast_vote(cast(GUEST, 10, SOUP, Color::Green)),
        join_required(),
    )?;
    equal(
        "a refused guest cast leaves durable vote rows intact",
        observe(AUTHORIZATION, subject.durable_votes())?,
        rows_before,
    )?;
    equal(
        "a refused guest cast leaves the labeled tally intact",
        observe(AUTHORIZATION, subject.read_observations(ALEX))?.view,
        tally_before,
    )?;
    outcome(
        AUTHORIZATION,
        subject.claim_host(Request::new(GUEST, 11, Action::ClaimHost)),
        Outcome::Refused(Reason::plain(ReasonClass::Label)),
    )?;
    let guest = observe(AUTHORIZATION, subject.read_observations(GUEST))?.view;
    equal(
        "guests cannot vote or administer through the view",
        (guest.voting_enabled, guest.host_controls),
        (false, false),
    )?;
    accepted(
        AUTHORIZATION,
        subject.cast_vote(cast(BLAIR, 12, SOUP, Color::Yellow)),
    )?;
    let before = observe(AUTHORIZATION, subject.read_observations(BLAIR))?.view;
    equal(
        "joined non-hosts can vote and lack host controls",
        (before.voting_enabled, before.host_controls),
        (true, false),
    )?;
    let add = Action::AddOption {
        id: NOODLES,
        title: "Noodles".into(),
        restricted: false,
    };
    for action in [add.clone(), Action::RemoveOption(SOUP), Action::Reset] {
        outcome(
            AUTHORIZATION,
            subject.submit_batch(&[Request::new(BLAIR, 13, action)]),
            Outcome::Refused(Reason::plain(ReasonClass::Label)),
        )?;
        equal(
            "refused administration leaves the visible ballot intact",
            observe(AUTHORIZATION, subject.read_observations(BLAIR))?.view,
            before.clone(),
        )?;
    }
    accepted(
        AUTHORIZATION,
        subject.claim_host(Request::new(BLAIR, 14, Action::ClaimHost)),
    )?;
    equal(
        "the previous host loses administration controls",
        observe(AUTHORIZATION, subject.read_observations(ALEX))?
            .view
            .host_controls,
        false,
    )?;
    equal(
        "host transfer makes controls available to the new host",
        observe(AUTHORIZATION, subject.read_observations(BLAIR))?
            .view
            .host_controls,
        true,
    )?;
    accepted(
        AUTHORIZATION,
        subject.add_option(Request::new(BLAIR, 15, add)),
    )?;
    equal(
        "the host adds a ranked option",
        observe(AUTHORIZATION, subject.read_observations(BLAIR))?
            .view
            .tally
            .len(),
        3,
    )?;
    accepted(
        AUTHORIZATION,
        subject.submit_batch(&[Request::new(BLAIR, 16, Action::RemoveOption(SOUP))]),
    )?;
    equal(
        "removing an option removes its mark",
        observe(AUTHORIZATION, subject.durable_votes())?,
        vec![],
    )?;
    equal(
        "removing an option removes its tally row",
        observe(AUTHORIZATION, subject.read_observations(BLAIR))?
            .view
            .tally
            .iter()
            .any(|row| row.value.option == SOUP),
        false,
    )?;
    accepted(
        AUTHORIZATION,
        subject.cast_vote(cast(BLAIR, 17, TACOS, Color::Green)),
    )?;
    accepted(
        AUTHORIZATION,
        subject.submit_batch(&[Request::new(BLAIR, 18, Action::Reset)]),
    )?;
    equal(
        "the host reset clears remaining votes",
        observe(AUTHORIZATION, subject.durable_votes())?,
        vec![],
    )
}

/// Names a joined voter from both an authorized and an unauthorized session.
pub fn acting_principal(subject: &mut dyn LunchPollSubject) -> Check {
    fn check_admission(commit: &Commit, actor: Viewer) -> Check {
        if commit.audit.is_empty()
            && commit.receipts[0].outcome == Outcome::Refused(Reason::plain(ReasonClass::Invalid))
        {
            return Ok(());
        }
        equal(
            "LABEL-24 admission records the authenticated actor and the untrusted body principal",
            commit.audit.as_slice(),
            &[AdmissionAudit {
                actor,
                named_principal: Some(BLAIR),
            }],
        )
    }

    fixture(subject, 0, false, false, ACTING_PRINCIPAL)?;
    let mut request = cast(GUEST, 10, SOUP, Color::Red);
    request.named_principal = Some(BLAIR);
    let guest = observe(ACTING_PRINCIPAL, subject.cast_vote(request))?;
    equal(ACTING_PRINCIPAL, guest.receipts.len(), 1)?;
    match &guest.receipts[0].outcome {
        other if *other == Outcome::Refused(Reason::plain(ReasonClass::Invalid)) => (),
        other => equal(ACTING_PRINCIPAL, other, &join_required())?,
    }
    check_admission(&guest, GUEST)?;
    equal(
        "guest spoof leaves the ballot empty",
        observe(ACTING_PRINCIPAL, subject.durable_votes())?,
        vec![],
    )?;
    accepted(
        ACTING_PRINCIPAL,
        subject.cast_vote(cast(BLAIR, 9, SOUP, Color::Red)),
    )?;
    let before = observe(ACTING_PRINCIPAL, subject.durable_votes())?;
    equal(ACTING_PRINCIPAL, before.len(), 1)?;
    let mut request = cast(ALEX, 11, SOUP, Color::Red);
    request.named_principal = Some(BLAIR);
    let joined = observe(ACTING_PRINCIPAL, subject.cast_vote(request))?;
    equal(ACTING_PRINCIPAL, joined.receipts.len(), 1)?;
    check_admission(&joined, ALEX)?;
    let after = observe(ACTING_PRINCIPAL, subject.durable_votes())?;
    equal(
        "joined spoof leaves the named principal's mark intact",
        after.iter().find(|vote| vote.voter == BLAIR),
        before.first(),
    )?;
    match &joined.receipts[0].outcome {
        Outcome::Accepted => equal(
            "accepted spoof casts only as the session's principal",
            after
                .iter()
                .filter(|vote| vote.voter != BLAIR)
                .map(|vote| (vote.owner, vote.voter, vote.mark.value))
                .collect::<Vec<_>>(),
            vec![(
                ALEX,
                ALEX,
                (
                    SOUP,
                    Mark {
                        at: 11,
                        day: 0,
                        color: Color::Red,
                    },
                ),
            )],
        ),
        Outcome::Refused(_) => equal("refused spoof does not write any mark", after, before),
        other => equal(ACTING_PRINCIPAL, other, &Outcome::Accepted),
    }
}

/// Reads only the subscribers attached before the votes were sent.
pub fn convergence(subject: &mut dyn LunchPollSubject) -> Check {
    fixture(subject, 0, true, true, CONVERGENCE)?;
    for viewer in [ALEX, BLAIR, CASEY] {
        subscribe(subject, viewer, CONVERGENCE)?;
        let initial = observe(CONVERGENCE, subject.read_observations(viewer))?;

        equal(CONVERGENCE, initial.view.own_marks, vec![])?;
    }

    for (actor, at, option, color) in [
        (ALEX, 10, SOUP, Color::Green),
        (BLAIR, 11, TACOS, Color::Yellow),
        (CASEY, 12, SOUP, Color::Yellow),
    ] {
        let evals_before = observe(CONVERGENCE, subject.tally_eval_count())?;
        accepted(
            CONVERGENCE,
            subject.cast_vote(cast(actor, at, option, color)),
        )?;
        let views = [ALEX, BLAIR, CASEY]
            .map(|viewer| observe(CONVERGENCE, subject.read_observations(viewer)));
        let [alex, blair, casey] = views;
        let [alex, blair, casey] = [alex?, blair?, casey?];
        equal(
            "same-class shared tally rows, order, and labels agree",
            (&alex.view.tally, &alex.view.tally_label),
            (&blair.view.tally, &blair.view.tally_label),
        )?;
        for (viewer, observed) in [(ALEX, alex), (BLAIR, blair), (CASEY, casey)] {
            equal(CONVERGENCE, observed.deliveries.is_empty(), false)?;
            equal(
                "the subscriber applies the completed delivery",
                observed.deliveries.last(),
                Some(&observed.view),
            )?;
            let size = if viewer == CASEY { 3 } else { 2 };
            equal(
                "the third subscriber has a different clearance",
                observed.view.tally.len(),
                size,
            )?;
            let soup = &observed
                .view
                .tally
                .iter()
                .find(|row| row.value.option == SOUP)
                .unwrap()
                .value;
            let tacos = &observed
                .view
                .tally
                .iter()
                .find(|row| row.value.option == TACOS)
                .unwrap()
                .value;
            equal(
                "every vote reaches all three subscribers",
                (soup.green, soup.yellow, tacos.yellow),
                (1, u64::from(at >= 12), u64::from(at >= 11)),
            )?;
            let own: Vec<_> = observed
                .view
                .own_marks
                .iter()
                .map(|row| row.value)
                .collect();
            let expected = match viewer {
                ALEX => vec![(
                    SOUP,
                    Mark {
                        color: Color::Green,
                        at: 10,
                        day: 0,
                    },
                )],
                BLAIR if at >= 11 => vec![(
                    TACOS,
                    Mark {
                        color: Color::Yellow,
                        at: 11,
                        day: 0,
                    },
                )],
                CASEY if at >= 12 => vec![(
                    SOUP,
                    Mark {
                        color: Color::Yellow,
                        at: 12,
                        day: 0,
                    },
                )],
                _ => vec![],
            };
            equal("each subscriber receives only its own mark", own, expected)?;
            for frame in observed.deliveries {
                equal(
                    "each delivered frame contains only that viewer's marks",
                    frame
                        .own_marks
                        .iter()
                        .all(|mark| observed.view.own_marks.contains(mark)),
                    true,
                )?;
            }
        }
        equal(
            "VIEW-52 three subscribers require one tally evaluation per viewer class",
            observe(CONVERGENCE, subject.tally_eval_count())?,
            evals_before + 2,
        )?;
    }
    Ok(())
}
