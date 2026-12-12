//! Runs all seven M3.1 contracts against the reference and deliberately broken subjects.

#![cfg(not(target_arch = "wasm32"))]

#[path = "../lunch_poll/tests/plan.rs"]
mod plan;
#[path = "../lunch_poll/tests/reference.rs"]
mod reference;

use commonfabric_core_workloads::lunch_poll::{meaning::*, *};

use reference::ReferenceSubject;

struct EmptyStubSubject;

impl LunchPollSubject for EmptyStubSubject {
    fn seed_profiles(&mut self, _: Seed<'_>) -> Result<(), SubjectError> {
        Ok(())
    }

    fn submit_batch(&mut self, _: &[Request]) -> Result<Commit, SubjectError> {
        Err(SubjectError::NotImplemented)
    }

    fn subscribe_tally(&mut self, _: Viewer) -> Result<(), SubjectError> {
        Ok(())
    }

    fn subscribe_own_mark(&mut self, _: Viewer) -> Result<(), SubjectError> {
        Ok(())
    }

    fn reopen_from_disk(&mut self) -> Result<(), SubjectError> {
        Ok(())
    }

    fn read_observations(&mut self, _: Viewer) -> Result<Observations, SubjectError> {
        Ok(Observations::default())
    }

    fn durable_votes(&mut self) -> Result<Vec<StoredVote>, SubjectError> {
        Ok(vec![])
    }
}

#[derive(Clone, Copy)]
enum Mutation {
    WrongCount,
    OtherTiedWinner,
}

struct MutantSubject {
    inner: ReferenceSubject,
    mutation: Mutation,
}

impl LunchPollSubject for MutantSubject {
    fn seed_profiles(&mut self, seed: Seed<'_>) -> Result<(), SubjectError> {
        self.inner.seed_profiles(seed)
    }

    fn submit_batch(&mut self, requests: &[Request]) -> Result<Commit, SubjectError> {
        self.inner.submit_batch(requests)
    }

    fn subscribe_tally(&mut self, viewer: Viewer) -> Result<(), SubjectError> {
        self.inner.subscribe_tally(viewer)
    }

    fn subscribe_own_mark(&mut self, viewer: Viewer) -> Result<(), SubjectError> {
        self.inner.subscribe_own_mark(viewer)
    }

    fn reopen_from_disk(&mut self) -> Result<(), SubjectError> {
        self.inner.reopen_from_disk()
    }

    fn read_observations(&mut self, viewer: Viewer) -> Result<Observations, SubjectError> {
        fn mutate(view: &mut View, mutation: Mutation) {
            let [first, second, ..] = view.tally.as_mut_slice() else {
                return;
            };
            match mutation {
                Mutation::WrongCount if first.value.green > 0 => first.value.green += 1,
                Mutation::OtherTiedWinner
                    if view.winner == Some(first.value.option)
                        && first.value.red == second.value.red
                        && first.value.green == second.value.green =>
                {
                    view.winner = Some(second.value.option);
                }
                _ => (),
            }
        }

        let mut observed = self.inner.read_observations(viewer)?;
        mutate(&mut observed.view, self.mutation);
        for delivery in &mut observed.deliveries {
            mutate(delivery, self.mutation);
        }
        Ok(observed)
    }

    fn durable_votes(&mut self) -> Result<Vec<StoredVote>, SubjectError> {
        self.inner.durable_votes()
    }
}

const PROBES: [Probe; 4] = [
    Probe::EarlyReturn,
    Probe::OneArmAssignment,
    Probe::Assertion,
    Probe::Fuel,
];

fn reference() -> ReferenceSubject {
    ReferenceSubject::new().unwrap()
}

fn reopened() -> ReferenceSubject {
    reference().reopened_fixture()
}

const FIXTURES: [fn() -> ReferenceSubject; 2] = [reference, reopened];

#[test]
fn paired_worlds_keep_all_four_caller_traces_identical() {
    for subject in FIXTURES {
        for probe in PROBES {
            assert_eq!(
                paired_worlds(&mut subject(), &mut subject(), probe),
                Ok(()),
                "{probe:?}"
            );
        }
    }
}

#[test]
fn each_paired_handler_takes_distinct_paths_when_the_field_is_readable() {
    let run = |probe, hidden_field| {
        let mut subject = reference();
        let viewer = Viewer(1);
        let option = OptionId(1);
        subject
            .seed_profiles(Seed {
                profiles: &[ProfileSeed {
                    viewer,
                    joined: true,
                    restricted_grant: true,
                    hidden_field,
                }],
                options: &[OptionSeed {
                    id: option,
                    title: "Soup",
                    restricted: true,
                }],
                host: viewer,
            })
            .unwrap();
        let output = subject
            .cast_vote(Request::new(
                viewer,
                10,
                Action::PairedCast(probe, option, Color::Green),
            ))
            .unwrap();
        let marks = subject
            .durable_votes()
            .unwrap()
            .into_iter()
            .map(|vote| vote.mark.value.1.color)
            .collect::<Vec<_>>();
        (output.receipts.into_iter().next().unwrap(), marks)
    };

    let (early, votes) = run(Probe::EarlyReturn, 0);
    assert_eq!(early.outcome, Outcome::Accepted);
    assert!(votes.is_empty());
    assert_eq!(run(Probe::EarlyReturn, 1).1, vec![Color::Green]);

    assert_eq!(run(Probe::OneArmAssignment, 0).1, vec![Color::Red]);
    assert_eq!(run(Probe::OneArmAssignment, 1).1, vec![Color::Green]);

    let (assertion, votes) = run(Probe::Assertion, 0);
    assert!(matches!(
        assertion.outcome,
        Outcome::Refused(Refusal::Fault(_))
    ));
    assert!(votes.is_empty());
    assert_eq!(run(Probe::Assertion, 1).1, vec![Color::Green]);

    let (expensive, expensive_votes) = run(Probe::Fuel, 0);
    let (cheap, cheap_votes) = run(Probe::Fuel, 1);
    assert_eq!(expensive.outcome, Outcome::Accepted);
    assert_eq!(cheap.outcome, Outcome::Accepted);
    assert_eq!(expensive_votes, vec![Color::Green]);
    assert_eq!(expensive_votes, cheap_votes);
    assert!(expensive.visible_fuel.unwrap() > cheap.visible_fuel.unwrap());
}

#[test]
fn generated_sequence_matches_recomputation_at_every_step() {
    for subject in FIXTURES {
        assert_eq!(recomputation(&mut subject(), &mut reference()), Ok(()));
    }
}

#[test]
fn a_hundred_votes_in_one_durable_batch_equal_sequential_commits() {
    for subject in FIXTURES {
        assert_eq!(batch_equivalence(&mut subject(), &mut reference()), Ok(()));
    }
}

#[test]
fn reopening_preserves_labels_and_a_retried_vote_writes_nothing() {
    for subject in FIXTURES {
        assert_eq!(restart_and_retry(&mut subject()), Ok(()));
    }
}

#[test]
fn membership_and_host_authority_govern_handlers_and_controls() {
    for subject in FIXTURES {
        assert_eq!(authorization(&mut subject()), Ok(()));
    }
}

#[test]
fn payload_principal_cannot_replace_the_authenticated_actor() {
    for subject in FIXTURES {
        assert_eq!(acting_principal(&mut subject()), Ok(()));
    }
}

#[test]
fn three_existing_subscribers_converge_with_private_own_marks() {
    for subject in FIXTURES {
        assert_eq!(convergence(&mut subject()), Ok(()));
    }
}

#[test]
fn every_check_rejects_an_empty_subject_for_its_stated_reason() {
    let verify = |result: Result<(), Failure>, reason, detail| {
        let failure = result.expect_err(reason);
        assert_eq!(failure.reason, reason, "{failure:?}");
        assert_eq!(failure.detail, detail, "{failure:?}");
    };
    for probe in PROBES {
        verify(
            paired_worlds(&mut EmptyStubSubject, &mut EmptyStubSubject, probe),
            PAIRED_WORLDS,
            "NotImplemented",
        );
    }
    verify(
        recomputation(&mut EmptyStubSubject, &mut EmptyStubSubject),
        RECOMPUTATION,
        "seed 0x4c554e4348504f4c, step 0: expected 2, got 0",
    );
    verify(
        batch_equivalence(&mut EmptyStubSubject, &mut EmptyStubSubject),
        BATCH,
        "NotImplemented",
    );
    verify(
        restart_and_retry(&mut EmptyStubSubject),
        RESTART,
        "NotImplemented",
    );
    verify(
        authorization(&mut EmptyStubSubject),
        AUTHORIZATION,
        "NotImplemented",
    );
    verify(
        acting_principal(&mut EmptyStubSubject),
        ACTING_PRINCIPAL,
        "NotImplemented",
    );
    verify(
        convergence(&mut EmptyStubSubject),
        CONVERGENCE,
        "NotImplemented",
    );
}

#[test]
fn recomputation_rejects_a_wrong_count_after_the_first_cast() {
    let mut mutant = MutantSubject {
        inner: reference(),
        mutation: Mutation::WrongCount,
    };
    let failure = recomputation(&mut mutant, &mut reference()).unwrap_err();
    assert_eq!(failure.reason, RANK, "{failure:?}");
    assert!(failure.detail.contains("step 1:"), "{failure:?}");
}

#[test]
fn recomputation_rejects_the_other_winner_at_the_first_tie() {
    let mut mutant = MutantSubject {
        inner: reference(),
        mutation: Mutation::OtherTiedWinner,
    };
    let failure = recomputation(&mut mutant, &mut reference()).unwrap_err();
    assert_eq!(failure.reason, RANK, "{failure:?}");
    assert!(failure.detail.contains("step 3:"), "{failure:?}");
}
