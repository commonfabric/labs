use commonfabric_core_kernel::FactoredLabel;
use commonfabric_core_workloads::lunch_poll::{meaning::*, *};

use super::reference::ReferenceSubject as Oracle;

struct EmptyStubSubject;

impl LunchPollSubject for EmptyStubSubject {
    fn seed_profiles(&mut self, _: Seed<'_>) -> Result<(), SubjectError> {
        Ok(())
    }

    fn submit_batch(&mut self, requests: &[Request]) -> Result<Commit, SubjectError> {
        let mut commit = Commit::default();
        if let [_] = requests {
            commit.receipts.push(Receipt {
                outcome: Outcome::Accepted,
                visible_fuel: None,
                reported_timing: None,
            });
        }
        Ok(commit)
    }

    fn subscribe_tally(&mut self, _: Viewer) -> Result<(), SubjectError> {
        Ok(())
    }

    fn subscribe_own_mark(&mut self, _: Viewer) -> Result<(), SubjectError> {
        Ok(())
    }

    fn unsubscribe(&mut self, _: Viewer) -> Result<(), SubjectError> {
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

    fn durable_label_classes(&mut self) -> Result<Vec<FactoredLabel>, SubjectError> {
        Ok(vec![])
    }

    fn tally_eval_count(&mut self) -> Result<u64, SubjectError> {
        Ok(0)
    }
}

#[derive(Clone, Copy)]
enum Mutation {
    WrongCount,
    OtherTiedWinner,
    SkipProbe,
    SplitReconnect,
    PrivateReconnectMark,
    Syncs(u64),
}

struct MutantSubject {
    inner: Subject,
    mutation: Mutation,
}

impl LunchPollSubject for MutantSubject {
    fn seed_profiles(&mut self, seed: Seed<'_>) -> Result<(), SubjectError> {
        self.inner.seed_profiles(seed)
    }

    fn submit_batch(&mut self, requests: &[Request]) -> Result<Commit, SubjectError> {
        if let [request] = requests
            && matches!(self.mutation, Mutation::SkipProbe)
            && matches!(request.action, Action::PairedCast(..))
        {
            return Ok(Commit {
                receipts: vec![Receipt {
                    outcome: Outcome::Undisclosed,
                    visible_fuel: None,
                    reported_timing: None,
                }],
                ..Default::default()
            });
        }
        let mut commit = self.inner.submit_batch(requests)?;
        if let Mutation::Syncs(syncs) = self.mutation {
            commit.syncs = syncs;
        }
        Ok(commit)
    }

    fn subscribe_tally(&mut self, viewer: Viewer) -> Result<(), SubjectError> {
        self.inner.subscribe_tally(viewer)
    }

    fn subscribe_own_mark(&mut self, viewer: Viewer) -> Result<(), SubjectError> {
        self.inner.subscribe_own_mark(viewer)
    }

    fn unsubscribe(&mut self, viewer: Viewer) -> Result<(), SubjectError> {
        self.inner.unsubscribe(viewer)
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
        if !observed.deliveries.is_empty()
            && matches!(
                self.mutation,
                Mutation::SplitReconnect | Mutation::PrivateReconnectMark
            )
        {
            let mut intermediate = observed.view.clone();
            intermediate.own_marks.clear();
            if matches!(self.mutation, Mutation::PrivateReconnectMark)
                && viewer == Viewer(2)
                && let Some(other) = self
                    .inner
                    .durable_votes()?
                    .into_iter()
                    .find(|vote| vote.voter == Viewer(1))
            {
                intermediate.own_marks.push(other.mark);
            }
            observed.deliveries.insert(0, intermediate);
        }
        mutate(&mut observed.view, self.mutation);
        for delivery in &mut observed.deliveries {
            mutate(delivery, self.mutation);
        }
        Ok(observed)
    }

    fn durable_votes(&mut self) -> Result<Vec<StoredVote>, SubjectError> {
        self.inner.durable_votes()
    }

    fn durable_label_classes(&mut self) -> Result<Vec<FactoredLabel>, SubjectError> {
        self.inner.durable_label_classes()
    }

    fn tally_eval_count(&mut self) -> Result<u64, SubjectError> {
        self.inner.tally_eval_count()
    }
}

const PROBES: [Probe; 4] = [
    Probe::EarlyReturn,
    Probe::OneArmAssignment,
    Probe::Assertion,
    Probe::Fuel,
];

fn reference() -> Subject {
    Subject::new().unwrap()
}

fn reopened() -> Subject {
    reference().reopened_fixture()
}

const FIXTURES: [fn() -> Subject; 2] = [reference, reopened];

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
fn readable_controls_reject_a_backend_that_skips_each_probe() {
    for probe in PROBES {
        let skip = || MutantSubject {
            inner: reference(),
            mutation: Mutation::SkipProbe,
        };
        let failure = paired_worlds(&mut skip(), &mut skip(), probe).unwrap_err();
        assert_eq!(
            failure.reason, "the readable control must execute the probe's selected branch",
            "{probe:?}: {failure:?}"
        );
    }
}

#[test]
fn generated_sequence_matches_recomputation_at_every_step() {
    for subject in FIXTURES {
        assert_eq!(
            recomputation(&mut subject(), &mut Oracle::new().unwrap()),
            Ok(())
        );
    }
}

#[test]
fn a_hundred_votes_in_one_durable_batch_equal_sequential_commits() {
    for subject in FIXTURES {
        assert_eq!(
            batch_equivalence(&mut subject(), &mut Oracle::new().unwrap()),
            Ok(())
        );
    }
}

#[test]
fn a_wal_restart_in_one_subject_leaves_its_turns_equal() {
    let restarting = || reference().restarting_wal();
    assert_eq!(
        paired_worlds(&mut restarting(), &mut reference(), Probe::EarlyReturn),
        Ok(())
    );
    assert_eq!(
        batch_equivalence(&mut restarting(), &mut Oracle::new().unwrap()),
        Ok(())
    );
}

#[test]
fn batch_equivalence_rejects_a_batch_with_no_sync_or_more_than_two() {
    for syncs in [0, 3] {
        let mut subject = MutantSubject {
            inner: reference(),
            mutation: Mutation::Syncs(syncs),
        };
        assert_eq!(
            batch_equivalence(&mut subject, &mut Oracle::new().unwrap()),
            Err(Failure {
                reason: "T-STORE-2 durable commit boundaries",
                detail: format!("expected 1 or 2 syncs for one transaction, got {syncs}"),
            })
        );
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
            "expected [Undisclosed], got [Accepted]",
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
        "expected 100, got 0",
    );
    verify(
        restart_and_retry(&mut EmptyStubSubject),
        RESTART,
        "expected 1, got 0",
    );
    let guest_failure = format!(
        "expected {:?}, got Accepted",
        Outcome::Refused(commonfabric_core_abi::outcome::ReceivedReason::detailed(
            commonfabric_core_abi::outcome::Detail::Handler(
                "Join the poll before voting.".encode_utf16().collect()
            )
        ))
    );
    verify(
        authorization(&mut EmptyStubSubject),
        AUTHORIZATION,
        &guest_failure,
    );
    verify(
        acting_principal(&mut EmptyStubSubject),
        ACTING_PRINCIPAL,
        &guest_failure,
    );
    verify(
        convergence(&mut EmptyStubSubject),
        CONVERGENCE,
        "expected false, got true",
    );
}

#[test]
fn recomputation_rejects_a_wrong_count_after_the_first_cast() {
    let mut mutant = MutantSubject {
        inner: reference(),
        mutation: Mutation::WrongCount,
    };
    let failure = recomputation(&mut mutant, &mut Oracle::new().unwrap()).unwrap_err();
    assert_eq!(failure.reason, RANK, "{failure:?}");
    assert!(failure.detail.contains("step 1:"), "{failure:?}");
}

#[test]
fn recomputation_rejects_the_other_winner_at_the_first_tie() {
    let mut mutant = MutantSubject {
        inner: reference(),
        mutation: Mutation::OtherTiedWinner,
    };
    let failure = recomputation(&mut mutant, &mut Oracle::new().unwrap()).unwrap_err();
    assert_eq!(failure.reason, RANK, "{failure:?}");
    assert!(failure.detail.contains("step 3:"), "{failure:?}");
}

#[test]
fn recomputation_accepts_split_frames_at_the_same_completed_projection() {
    let mut subject = MutantSubject {
        inner: reference(),
        mutation: Mutation::SplitReconnect,
    };
    assert_eq!(
        recomputation(&mut subject, &mut Oracle::new().unwrap()),
        Ok(())
    );
}

#[test]
fn recomputation_rejects_a_private_mark_in_an_intermediate_frame() {
    let mut subject = MutantSubject {
        inner: reference(),
        mutation: Mutation::PrivateReconnectMark,
    };
    let failure = recomputation(&mut subject, &mut Oracle::new().unwrap()).unwrap_err();
    assert_eq!(
        failure.reason, "every frame exposes only the viewer's readable own marks",
        "{failure:?}"
    );
}
