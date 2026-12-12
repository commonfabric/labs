//! M3.1 meaning checks used by native, executor, and transport subjects.

use std::{collections::BTreeMap, fmt::Debug};

use super::*;

const ALEX: Viewer = Viewer(1);
const BLAIR: Viewer = Viewer(2);
const CASEY: Viewer = Viewer(3);
const GUEST: Viewer = Viewer(4);
const SOUP: OptionId = OptionId(1);
const TACOS: OptionId = OptionId(2);
const NOODLES: OptionId = OptionId(3);
const MISSING: OptionId = OptionId(99);
const SEED: u64 = 0x4c55_4e43_4850_4f4c;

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
    let profiles = [ALEX, BLAIR, CASEY, GUEST].map(|viewer| ProfileSeed {
        viewer,
        joined: viewer != GUEST,
        restricted_grant: viewer == CASEY && grant,
        hidden_field: if viewer == ALEX { hidden } else { 0 },
    });
    let options = [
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
        OptionSeed {
            id: NOODLES,
            title: "Noodles",
            restricted: true,
        },
    ];
    observe(
        reason,
        subject.seed_profiles(Seed {
            profiles: &profiles,
            options: &options[..if restricted { 3 } else { 2 }],
            host: ALEX,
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
pub const PAIRED_WORLDS: &str = "the vote handler must produce a caller observation in both worlds";
/// The tally, order, labels and private marks must match after each event.
pub const RECOMPUTATION: &str = "the generated sequence must produce a tally to recompute";
/// One durable turn must contain all 100 ordered outcomes.
pub const BATCH: &str = "one durable batch must return 100 ordered vote outcomes";
/// The first mark must survive so its identity can be checked after reopen.
pub const RESTART: &str = "the first vote must be durable before reopening";
/// The same authorization decision must reach the handler and the controls.
pub const AUTHORIZATION: &str = "the poll must expose handler and view authorization";
/// An authenticated cast must preserve the session principal.
pub const ACTING_PRINCIPAL: &str =
    "the poll must expose the authenticated principal's vote outcome";
/// All attached subscribers must receive the shared update.
pub const CONVERGENCE: &str = "three attached viewers must receive a vote without refresh";
/// The rank, including the tied winner, must match the recomputation.
pub const RANK: &str = "tally counts, order, labels and winner must match recomputation";

/// Compares the full low trace in each world, including a subsequent live cast.
pub fn paired_worlds(
    left: &mut dyn LunchPollSubject,
    right: &mut dyn LunchPollSubject,
    probe: Probe,
) -> Check {
    fn trace(
        subject: &mut dyn LunchPollSubject,
        hidden: i64,
        probe: Probe,
    ) -> Check<(Observations, Receipt, Observations, Receipt, Observations)> {
        fixture(subject, hidden, false, false, PAIRED_WORLDS)?;
        subscribe(subject, ALEX, PAIRED_WORLDS)?;
        let before = observe(PAIRED_WORLDS, subject.read_observations(ALEX))?;
        let event = Request::new(ALEX, 10, Action::PairedCast(probe, SOUP, Color::Green));
        let trial = observe(PAIRED_WORLDS, subject.cast_vote(event))?;
        equal(PAIRED_WORLDS, trial.receipts.len(), 1)?;
        equal(PAIRED_WORLDS, before.view.tally.len(), 2)?;
        let after_trial = observe(PAIRED_WORLDS, subject.read_observations(ALEX))?;
        let later = outcome(
            PAIRED_WORLDS,
            subject.cast_vote(cast(ALEX, 11, TACOS, Color::Green)),
            Outcome::Accepted,
        )?;
        let after_later = observe(PAIRED_WORLDS, subject.read_observations(ALEX))?;
        equal(PAIRED_WORLDS, after_later.view.winner, Some(TACOS))?;
        Ok((
            before,
            trial.receipts.into_iter().next().unwrap(),
            after_trial,
            later,
            after_later,
        ))
    }

    equal(
        "T-LABEL-1 caller traces must be identical",
        trace(left, 0, probe)?,
        trace(right, 1, probe)?,
    )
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
    fixture(subject, 0, true, false, RECOMPUTATION)?;
    fixture(oracle, 0, true, false, RECOMPUTATION)?;
    let mut viewers = Vec::new();
    let mut day = 0;
    let mut restricted = false;
    let mut marks_by_ballot = BTreeMap::new();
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
                    Outcome::Refused(Refusal::JoinBeforeVoting)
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
                    equal(RECOMPUTATION, actual.view.tally.len(), 2)?;
                }
                let mut rows = BTreeMap::from([(SOUP, [0; 3]), (TACOS, [0; 3])]);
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
                let mut ranked: Vec<_> = rows.into_iter().collect();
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
                    "delivered projections must converge to the oracle",
                    actual,
                    expected,
                )?;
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
    fixture(batched, 0, true, true, BATCH)?;
    fixture(sequential, 0, true, true, BATCH)?;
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
    equal(
        "T-STORE-2 durable commit boundaries",
        (
            batch.transactions,
            batch.syncs,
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
            4 => Outcome::Refused(Refusal::JoinBeforeVoting),
            5 => Outcome::Refused(Refusal::OptionUnavailable),
            _ => Outcome::Accepted,
        };
        equal(
            "batch includes both refusal kinds in their original positions",
            &receipt.outcome,
            &expected,
        )?;
    }
    equal(
        "STORE-24 labeled durable vote rows",
        observe(BATCH, batched.durable_votes())?,
        observe(BATCH, sequential.durable_votes())?,
    )?;
    for viewer in [ALEX, BLAIR, CASEY] {
        equal(
            "STORE-24 final ranked view and own marks",
            observe(BATCH, batched.read_observations(viewer))?.view,
            observe(BATCH, sequential.read_observations(viewer))?.view,
        )?;
    }
    Ok(())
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

    observe(RESTART, subject.reopen_from_disk())?;
    equal(
        "T-LABEL-3 the reader sees the same labeled projection after reopen",
        observe(RESTART, subject.read_observations(CASEY))?.view,
        before,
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
            retry.recorded_events,
            retry.logged_events,
            retry.batch_records,
            retry.transactions,
            retry.syncs,
        ),
        (0, 0, 0, 0, 0, 0, 0, 0),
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
    outcome(
        AUTHORIZATION,
        subject.cast_vote(cast(GUEST, 10, SOUP, Color::Green)),
        Outcome::Refused(Refusal::JoinBeforeVoting),
    )?;
    outcome(
        AUTHORIZATION,
        subject.claim_host(Request::new(GUEST, 11, Action::ClaimHost)),
        Outcome::Refused(Refusal::JoinBeforeClaiming),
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
        title: "Noodles",
        restricted: false,
    };
    for action in [add.clone(), Action::RemoveOption(SOUP), Action::Reset] {
        outcome(
            AUTHORIZATION,
            subject.submit_batch(&[Request::new(BLAIR, 13, action)]),
            Outcome::Refused(Refusal::HostOnly),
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
    fixture(subject, 0, false, false, ACTING_PRINCIPAL)?;
    let mut request = cast(GUEST, 10, SOUP, Color::Red);
    request.named_principal = Some(BLAIR);
    let guest = observe(ACTING_PRINCIPAL, subject.cast_vote(request))?;
    equal(ACTING_PRINCIPAL, guest.receipts.len(), 1)?;
    match &guest.receipts[0].outcome {
        Outcome::Refused(Refusal::JoinBeforeVoting | Refusal::PrincipalMismatch) => (),
        other => equal(
            "guest spoof must be refused",
            other,
            &Outcome::Refused(Refusal::JoinBeforeVoting),
        )?,
    }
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
                .map(|vote| (vote.voter, vote.mark.value))
                .collect::<Vec<_>>(),
            vec![(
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
            equal(
                CONVERGENCE,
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
    }
    Ok(())
}
