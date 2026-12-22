//! Reopens a space whose turn failed, once the cause has passed.

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        sync::Arc,
        time::{Duration, Instant},
    };

    use commonfabric_core_exec::space_instance::{
        Review, ReviewSurface, Role, SpaceVerb, Subject, space_review_signing_bytes,
    };
    use commonfabric_core_identity::SigningKey;
    use commonfabric_core_store::{binding::ParkedRead, events::PrincipalId};

    use super::super::{
        CreationPolicy, DeliveryQueue, Directory, Peer, SpaceId, layout,
        routing::tests::{connect, create_space},
    };
    use crate::{
        HostResult,
        http::socket::Request,
        lifecycle::{Deployment, Lease},
        protocol::{ClientMessage, EventMessage, FrameMessage, Outcome},
    };

    const LIMIT: Duration = Duration::from_secs(20);

    struct Fixture {
        directory: Directory,
        id: SpaceId,
        instance: SpaceId,
        peer: Arc<Peer>,
        output: DeliveryQueue,
        _lease: Lease,
        root: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> HostResult<Self> {
            let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (lease, peer, output) = connect(&host);
            let root = tempfile::tempdir()?;
            let directory = Directory::open(
                root.path(),
                CreationPolicy {
                    default: Some(2),
                    ..Default::default()
                },
            )?;
            let (id, instance) = create_space(&directory, &peer)?;
            Ok(Self {
                directory,
                id,
                instance,
                peer,
                output,
                _lease: lease,
                root,
            })
        }

        fn file(&self, tree: &str) -> HostResult<PathBuf> {
            layout::locate(&self.root.path().canonicalize()?.join(tree), self.id)
        }

        fn batch(&self) -> HostResult<u64> {
            let database = self.file("data")?.join("space.sqlite");
            Ok(ParkedRead::open(database)?.head().batch)
        }

        /// Puts a directory where the space's restore journal was, so that
        /// every write and every recovery check that needs the journal fails.
        fn obstruct_journal(&self) -> HostResult<()> {
            let journal = self.file("restore")?;
            std::fs::rename(&journal, journal.with_extension("aside"))?;
            Ok(std::fs::create_dir(journal)?)
        }

        fn restore_journal(&self) -> HostResult<()> {
            let journal = self.file("restore")?;
            std::fs::remove_dir(&journal)?;
            Ok(std::fs::rename(journal.with_extension("aside"), journal)?)
        }

        /// A signed grant, which the server writes to the space and then to
        /// the restore journal.
        async fn grant(&self, event: u8) -> HostResult<EventMessage> {
            let member = SigningKey::from_seed(&[event; 32]).did().digest();
            let verb = SpaceVerb::Grant(Subject::Principal(PrincipalId(member)), Role::Reader);
            let time = crate::lifecycle::now();
            let shared = &self.directory.shared;
            let mut turn = shared.turn(self.id).await?;
            turn.slot.wake(shared, self.id)?;
            let nonce = turn
                .slot
                .live
                .as_mut()
                .unwrap()
                .core
                .reviews()
                .issue_nonce(
                    self.id,
                    verb.id(),
                    self.peer.session.principal,
                    false,
                    time as i64,
                    60_000,
                )
                .unwrap()
                .nonce;
            let signer = SigningKey::from_seed(&[2; 32]);
            let payload = space_review_signing_bytes(&Review {
                space_id: self.id,
                verb_id: verb.id(),
                args_digest: verb.args_digest(),
                nonce,
                gesture_time_ms: time as i64,
                surface: ReviewSurface::Terminal,
            });
            let evidence = commonfabric_core_identity::cose::SignedRecord {
                statement: &payload,
                signature: &signer.try_sign_cose(&payload).unwrap(),
                key: signer.public_key(),
            }
            .encode();
            Ok(EventMessage {
                space: self.id.to_vec(),
                instance: self.instance.to_vec(),
                handler: verb.id() as u32,
                client_event_id: vec![event; 32],
                plan: None,
                created_at_ms: time as f64,
                arguments: verb.arguments(),
                evidence: Some(evidence),
                session_values: vec![],
                owning_row: None,
                dependencies: vec![],
            })
        }

        async fn send(&mut self, event: &EventMessage) -> HostResult<Outcome> {
            let shared = &self.directory.shared;
            shared.dispatch(
                Some(shared.turn(self.id).await?),
                Default::default(),
                &self.peer,
                Request::View(ClientMessage::Event(event.clone()), Default::default()),
                Default::default(),
                Default::default(),
            )?;
            let (frame, _) = FrameMessage::decode_batch(&self.output.try_recv()?.0)?;
            assert_eq!(frame.outcomes[0].client_event_id, event.client_event_id);
            Ok(frame.outcomes[0].kind.clone())
        }

        /// Resends an event as a client does, whenever the server asks it to.
        async fn resend(&mut self, event: &EventMessage) -> HostResult<Outcome> {
            let start = Instant::now();
            loop {
                match self.send(event).await? {
                    Outcome::Busy { retry_after_ms } if start.elapsed() < LIMIT => {
                        tokio::time::sleep(Duration::from_millis(retry_after_ms.into())).await;
                    }
                    outcome => return Ok(outcome),
                }
            }
        }
    }

    #[tokio::test]
    async fn an_event_that_failed_before_its_commit_commits_once_the_cause_passes() -> HostResult<()>
    {
        let mut space = Fixture::new()?;
        let grant = space.grant(5).await?;
        let batch = space.batch()?;
        space.obstruct_journal()?;
        space.send(&grant).await.unwrap_err();
        assert_eq!(space.batch()?, batch);
        assert!(matches!(space.send(&grant).await?, Outcome::Busy { .. }));

        space.restore_journal()?;
        let outcome = space.resend(&grant).await?;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        assert_eq!(space.batch()?, batch + 1);
        Ok(())
    }

    #[tokio::test]
    async fn an_event_resent_after_a_failure_past_its_commit_gets_the_stored_receipt()
    -> HostResult<()> {
        let mut space = Fixture::new()?;
        // The first grant opens the journal, which the next one then finds open.
        let warm = space.grant(5).await?;
        let outcome = space.send(&warm).await?;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        let grant = space.grant(6).await?;
        let batch = space.batch()?;
        // The journal's own database takes the receipt after the commit.
        let journal = rusqlite::Connection::open(space.file("restore")?.with_extension("entries"))?;
        journal.execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON retries
             BEGIN SELECT RAISE(ABORT,'No space left'); END;",
        )?;
        let failure = space.send(&grant).await.unwrap_err();
        assert!(failure.to_string().contains("No space left"), "{failure}");
        assert_eq!(space.batch()?, batch + 1);
        assert!(matches!(space.send(&grant).await?, Outcome::Busy { .. }));

        journal.execute_batch("DROP TRIGGER full")?;
        let outcome = space.resend(&grant).await?;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        assert_eq!(space.batch()?, batch + 1);
        Ok(())
    }
}
