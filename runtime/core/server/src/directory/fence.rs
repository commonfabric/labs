//! Decides when a space whose turn failed may reopen, and logs each step.

use std::{
    error::Error,
    time::{Duration, Instant},
};

use commonfabric_core_store::binding::Error as StoreError;
use rusqlite::ErrorCode;

use super::SpaceId;

/// The failures that fenced one space. They outlast a reopening, so that a
/// space which keeps failing does not reopen more than once per delay.
#[derive(Default)]
pub(super) struct Faults {
    /// SQLite found the space's files damaged. Only a restart, after an
    /// operator's repair, reads them again.
    pub corrupt: bool,
    /// When to try reopening the space, while it is fenced.
    pub reopen_at: Option<Instant>,
    /// Failures since the last quiet interval.
    count: u32,
    last: Option<Instant>,
    cause: String,
    logged: bool,
    /// All failures, also those that a fenced space reports.
    #[cfg(test)]
    reported: u32,
}

impl Faults {
    const FIRST_DELAY: Duration = Duration::from_millis(250);
    pub const LONGEST_DELAY: Duration = Duration::from_secs(30);
    /// A space that has not failed for this long starts over at the first delay.
    const QUIET: Duration = Duration::from_secs(300);

    /// Notes why the space is fenced. A turn can report one failure more than
    /// once, and its first cause counts.
    pub fn record(&mut self, error: &(dyn Error + 'static), now: Instant) {
        #[cfg(test)]
        {
            self.reported += 1;
        }
        if self.corrupt || self.reopen_at.is_some() {
            return;
        }
        if self.last.is_none_or(|last| now - last > Self::QUIET) {
            self.count = 0;
        }
        self.corrupt = corrupt(error);
        if !self.corrupt {
            let delay = Self::FIRST_DELAY * 2_u32.pow(self.count.min(16));
            self.reopen_at = Some(now + delay.min(Self::LONGEST_DELAY));
        }
        self.count += 1;
        self.last = Some(now);
        let cause = error.to_string();
        if cause != self.cause {
            self.cause = cause;
            self.logged = false;
        }
    }

    /// Logs a new cause. Repeated attempts that fail alike add no lines.
    pub fn log(&mut self, id: &SpaceId) {
        if !std::mem::replace(&mut self.logged, true) {
            eprintln!("{}", self.report(id));
        }
    }

    fn report(&self, id: &SpaceId) -> String {
        let space = crate::auth::redacted_space(id);
        // An error from the file system can name the space's own files.
        let cause = crate::auth::scrub_log_text(&self.cause.replace(&crate::auth::hex(id), &space));
        if self.corrupt {
            format!("Damaged space {space} fenced until the server restarts: {cause}")
        } else {
            format!("Space {space} fenced: {cause}")
        }
    }

    pub fn reopened(&mut self, id: &SpaceId) {
        eprintln!("Space {} reopened", crate::auth::redacted_space(id));
        self.reopen_at = None;
        self.cause.clear();
        self.logged = false;
    }
}

/// Whether SQLite reported damage to the files. Reopening a space does not
/// read all its pages, so it could not tell that the damage is still there.
fn corrupt(error: &(dyn Error + 'static)) -> bool {
    let sqlite = |error: &rusqlite::Error| {
        matches!(
            error.sqlite_error_code(),
            Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase)
        )
    };
    let store = |error: &StoreError| matches!(error, StoreError::Sqlite(e) if sqlite(e));
    let mut next = Some(error);
    while let Some(error) = next {
        if error.downcast_ref().is_some_and(sqlite) || error.downcast_ref().is_some_and(store) {
            return true;
        }
        next = error.source();
    }
    false
}

/// The error of a read that finds a damaged page, which keeps a space fenced.
#[cfg(test)]
pub(super) fn damage() -> StoreError {
    StoreError::Sqlite(sqlite_failure(rusqlite::ffi::SQLITE_CORRUPT))
}

#[cfg(test)]
fn sqlite_failure(code: std::ffi::c_int) -> rusqlite::Error {
    rusqlite::Error::SqliteFailure(rusqlite::ffi::Error::new(code), None)
}

#[cfg(test)]
mod tests {
    use std::{
        path::PathBuf,
        sync::{Arc, atomic::Ordering},
    };

    use commonfabric_core_abi::{call::Value, space::arguments};
    use commonfabric_core_exec::space_instance::{
        Review, ReviewSurface, Role, SpaceVerb, SpaceVerbId, Subject, space_review_signing_bytes,
    };
    use commonfabric_core_identity::{DelegationId, Revocation, SigningKey, Target};
    use commonfabric_core_store::{binding::ParkedRead, events::PrincipalId};

    use super::*;

    use super::super::{
        CreationPolicy, DeliveryQueue, Directory, Peer, layout,
        routing::tests::{connect, create_seeded},
    };
    use crate::{
        HostResult,
        http::socket::Request,
        lifecycle::{Deployment, Lease, chain::Revocations},
        protocol::{
            ClientMessage, Describe, EventMessage, FrameMessage, Outcome, Refusal, ServerMessage,
            SubscribeMessage, ViewWindow,
        },
    };

    const LIMIT: Duration = Duration::from_secs(20);

    /// The seed of the key that `connect` signs in with.
    const PERSON: u8 = 2;

    struct Fixture {
        directory: Directory,
        id: SpaceId,
        instance: SpaceId,
        peer: Arc<Peer>,
        output: DeliveryQueue,
        _lease: Lease,
        root: tempfile::TempDir,
        revocations: Arc<dyn Revocations>,
    }

    impl Fixture {
        fn new() -> HostResult<Self> {
            Self::with_key(3)
        }

        /// The space is the home of the person whose session is open.
        fn home() -> HostResult<Self> {
            Self::with_key(PERSON)
        }

        fn with_key(seed: u8) -> HostResult<Self> {
            let mut host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
            let (lease, peer, output) = connect(&host);
            let root = tempfile::tempdir()?;
            let directory = Directory::open(
                root.path(),
                CreationPolicy {
                    default: Some(2),
                    ..Default::default()
                },
            )?;
            let (id, instance) = create_seeded(&directory, &peer, seed)?;
            let mut policy = host.config.delegations.take().ok_or("No policy")?;
            directory.install_revocations(&mut policy, &host.sessions)?;
            Ok(Self {
                directory,
                id,
                instance,
                peer,
                output,
                _lease: lease,
                root,
                revocations: policy.revocations,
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

        /// Parks the space, and puts a directory where its database was.
        async fn obstruct_database(&self) -> HostResult<()> {
            let parked = async {
                while self.directory.shared.heads.get(self.id).is_some() {
                    self.directory.park_idle(Duration::ZERO)?;
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
                HostResult::Ok(())
            };
            tokio::time::timeout(LIMIT, parked).await??;
            let database = self.file("data")?.join("space.sqlite");
            std::fs::rename(&database, database.with_extension("aside"))?;
            Ok(std::fs::create_dir(database)?)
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

        /// Whether the server takes the delegation `link` for revoked, or
        /// `None` if it cannot tell.
        fn revoked(&self, link: DelegationId) -> Option<bool> {
            let [person, delegate] = [PERSON, 9].map(|n| SigningKey::from_seed(&[n; 32]));
            self.revocations.revoked(person.did(), link, delegate.did())
        }

        /// The person's own event that revokes the delegation `link`.
        fn revocation(&self, link: DelegationId) -> HostResult<EventMessage> {
            let person = SigningKey::from_seed(&[PERSON; 32]);
            let statement = Revocation::sign(&person, person.did().clone(), Target::Id(link))?;
            Ok(EventMessage {
                space: self.id.to_vec(),
                instance: self.instance.to_vec(),
                handler: SpaceVerbId::RevokeDelegation as u32,
                client_event_id: link.repeat(2),
                plan: None,
                created_at_ms: crate::lifecycle::now() as f64,
                arguments: arguments(&[(1, Value::Bytes(statement.encode()?))].into())
                    .ok_or("Arguments")?,
                evidence: None,
                session_values: vec![],
                owning_row: None,
                dependencies: vec![],
            })
        }

        /// Fails one of the space's turns.
        async fn fail(&self, error: &(dyn Error + 'static)) -> HostResult<()> {
            let mut turn = self.directory.shared.turn(self.id).await?;
            turn.slot.fence(error);
            Ok(())
        }

        async fn request(&mut self, request: Request) -> HostResult<Vec<u8>> {
            let shared = &self.directory.shared;
            shared.dispatch(
                Some(shared.turn(self.id).await?),
                Default::default(),
                &self.peer,
                request,
                Default::default(),
                Default::default(),
            )?;
            Ok(self.output.try_recv()?.0)
        }

        async fn send(&mut self, event: &EventMessage) -> HostResult<Outcome> {
            let event_request =
                Request::View(ClientMessage::Event(event.clone()), Default::default());
            let (frame, _) = FrameMessage::decode_batch(&self.request(event_request).await?)?;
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

    #[test]
    fn reopening_waits_longer_after_each_failure_until_a_quiet_interval() {
        let mut faults = Faults::default();
        let start = Instant::now();
        let mut fail = |at: Duration| {
            faults.record(&StoreError::WritePoisoned, start + at);
            let delay = faults.reopen_at.take().unwrap() - (start + at);
            delay.as_millis()
        };
        let mut at = Duration::ZERO;
        let delays: Vec<_> = (0..9)
            .map(|_| {
                at += Duration::from_secs(1);
                fail(at)
            })
            .collect();
        assert_eq!(
            delays,
            [250, 500, 1000, 2000, 4000, 8000, 16_000, 30_000, 30_000]
        );
        assert_eq!(fail(at + Faults::QUIET), 30_000);
        assert_eq!(fail(at + 3 * Faults::QUIET), 250);
    }

    #[test]
    fn a_fence_is_logged_again_only_for_another_cause() {
        let mut faults = Faults::default();
        let mut lines = 0;
        for cause in ["full", "full", "full", "gone", "gone"] {
            faults.record(&std::io::Error::other(cause), Instant::now());
            lines += u32::from(!faults.logged);
            faults.log(&[1; 32]);
            faults.reopen_at = None;
        }
        assert_eq!(lines, 2);
    }

    #[test]
    fn only_damage_that_sqlite_reports_rules_out_reopening() {
        let failed = |error: &(dyn Error + 'static)| {
            let mut faults = Faults::default();
            faults.record(error, Instant::now());
            (faults.corrupt, faults.reopen_at.is_some())
        };
        let code = |code| StoreError::Sqlite(sqlite_failure(code));
        assert_eq!(failed(&damage()), (true, false));
        assert_eq!(failed(&code(rusqlite::ffi::SQLITE_NOTADB)), (true, false));
        assert_eq!(
            failed(&sqlite_failure(rusqlite::ffi::SQLITE_CORRUPT)),
            (true, false)
        );
        let wrapped = commonfabric_core_store::labels::Error::Binding(damage());
        assert_eq!(failed(&wrapped), (true, false));
        assert_eq!(failed(&code(rusqlite::ffi::SQLITE_FULL)), (false, true));
        assert_eq!(failed(&StoreError::WritePoisoned), (false, true));
    }

    #[test]
    fn a_log_line_names_the_space_only_by_its_redacted_identifier() {
        let id = [0x5a; 32];
        let (hex, did) = (crate::auth::hex(&id), crate::auth::did(&id));
        let mut faults = Faults::default();
        let error = std::io::Error::other(format!("cannot write {hex}.entries of {did}"));
        faults.record(&error, Instant::now());
        let line = faults.report(&id);
        let space = crate::auth::redacted_space(&id);
        assert!(
            line.starts_with(&format!("Space {space} fenced: ")),
            "{line}"
        );
        assert!(
            line.contains(&format!("cannot write {space}.entries")),
            "{line}"
        );
        assert!(!line.contains(&hex) && !line.contains(&did), "{line}");
        let mut faults = Faults::default();
        faults.record(&damage(), Instant::now());
        let line = faults.report(&id);
        assert!(
            line.starts_with(&format!("Damaged space {space} fenced ")),
            "{line}"
        );
    }

    #[tokio::test]
    async fn a_fenced_space_asks_for_every_request_again() -> HostResult<()> {
        use commonfabric_core_abi::{
            outcome_query::OutcomeQuery,
            resolve::{Resolve, Resolved, ResolvedMessage},
            source::SourceMessage,
            space::Review,
        };
        let mut space = Fixture::new()?;
        space.fail(&damage()).await?;
        let id = space.id;
        let refused = |bytes: &[u8]| {
            let Ok(ServerMessage::Refusal(refusal)) = ServerMessage::decode(bytes) else {
                panic!("Expected a refusal")
            };
            assert!(
                matches!(refusal.reason, Refusal::Busy { .. }),
                "{refusal:?}"
            );
            refusal.request_id
        };
        let request_id = 7;
        for request in [
            Request::Describe(Describe {
                space: id,
                instance: space.instance,
                request_id,
            }),
            Request::Review(Review {
                space_id: id,
                request_id,
                verb_id: 1,
            }),
            Request::Outcome(OutcomeQuery {
                request_id,
                space_id: id,
                target: [1; 32],
                client_event_id: [1; 32],
            }),
            Request::Source(SourceMessage::FetchSource {
                request_id,
                space: id.to_vec(),
                plan_hash: [1; 32],
            }),
            Request::View(
                ClientMessage::Subscribe(SubscribeMessage {
                    sub_id: 1,
                    request_id,
                    space: id.to_vec(),
                    instance: space.instance.to_vec(),
                    view: 1,
                    parameters: vec![],
                    window: ViewWindow {
                        cursor: vec![],
                        count: 1,
                    },
                    held_plan_hashes: vec![],
                    positions: None,
                    include_changes: false,
                    session_values: vec![],
                }),
                Default::default(),
            ),
        ] {
            assert_eq!(refused(&space.request(request).await?), request_id);
        }
        let address = format!("cf://localhost/{}/~space", crate::auth::did(&id));
        let resolve = Resolve {
            request_id,
            address: address.clone(),
        };
        let reply = space
            .request(Request::Resolve(
                resolve,
                commonfabric_core_address::parse_strict(&address).ok(),
            ))
            .await?;
        assert!(matches!(
            ResolvedMessage::decode(&reply).unwrap().result,
            Resolved::Unavailable { .. }
        ));
        Ok(())
    }

    #[tokio::test]
    async fn many_sessions_cause_one_attempt_to_open_a_space_for_each_delay() -> HostResult<()> {
        let space = Fixture::new()?;
        let shared = &space.directory.shared;
        // The test makes the attempt that the end of a delay makes.
        shared.hold_fences.store(true, Ordering::Relaxed);
        space.obstruct_database().await?;
        let host = Deployment::new(SigningKey::from_seed(&[1; 32]), Default::default())?;
        let mut tabs: Vec<_> = (0..20).map(|_| connect(&host)).collect();
        for attempts in 1..=3 {
            for (_, peer, output) in &mut tabs {
                let describe = Request::Describe(Describe {
                    space: space.id,
                    instance: space.instance,
                    request_id: attempts,
                });
                shared.dispatch(
                    Some(shared.turn(space.id).await?),
                    Default::default(),
                    peer,
                    describe,
                    Default::default(),
                    Default::default(),
                )?;
                let reply = ServerMessage::decode(&output.try_recv()?.0)?;
                assert!(
                    matches!(&reply, ServerMessage::Refusal(r)
                        if matches!(r.reason, Refusal::Busy { .. })),
                    "{reply:?}"
                );
            }
            let turn = shared.turn(space.id).await?;
            assert_eq!(turn.slot.faults.reported, attempts);
            shared.reopen_fenced(turn);
        }
        Ok(())
    }

    #[tokio::test]
    async fn timers_and_file_collection_go_on_past_a_space_that_cannot_open() -> HostResult<()> {
        let space = Fixture::new()?;
        let shared = &space.directory.shared;
        shared.hold_fences.store(true, Ordering::Relaxed);
        let (other, _) = create_seeded(&space.directory, &space.peer, 5)?;
        let jobs = shared.root.join("file-jobs");
        std::fs::create_dir_all(&jobs)?;
        let job = |id: &SpaceId| jobs.join(crate::auth::hex(id));
        // No space has the last identifier, so its job goes.
        let unknown = [0xff; 32];
        for id in [space.id, unknown] {
            std::fs::write(job(&id), [])?;
        }
        space.obstruct_database().await?;
        let now = std::time::SystemTime::now();
        for (id, wait) in [(space.id, 2), (other, 1)] {
            let due = now - Duration::from_secs(wait);
            shared.catalog.schedule(id, Some(due))?;
        }

        // The server's own maintenance can hold either space for a moment.
        let fired = async {
            while !shared.fenced(space.id) || shared.catalog.due(now)? != [space.id] {
                space.directory.wake_due(now)?;
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            HostResult::Ok(())
        };
        tokio::time::timeout(LIMIT, fired).await??;
        assert!(!shared.fenced(other));
        space.directory.collect_files()?;
        assert!(job(&space.id).exists() && !job(&unknown).exists());
        Ok(())
    }

    #[tokio::test]
    async fn a_space_with_damaged_files_stays_fenced() -> HostResult<()> {
        let mut space = Fixture::new()?;
        let grant = space.grant(5).await?;
        // The recovery checks fail as long as the journal is missing.
        space.obstruct_journal()?;
        space.fail(&StoreError::WritePoisoned).await?;
        let shared = &space.directory.shared;
        for _ in 0..3 {
            shared.reopen_fenced(shared.turn(space.id).await?);
            assert!(shared.fenced(space.id));
        }
        assert!(matches!(space.send(&grant).await?, Outcome::Busy { .. }));

        // SQLite's own report rules out even an attempt.
        let mut space = Fixture::new()?;
        let grant = space.grant(5).await?;
        space.fail(&damage()).await?;
        assert_eq!(
            space.directory.shared.fenced_for_ms(space.id),
            Some(Faults::LONGEST_DELAY.as_millis() as u32)
        );
        assert!(matches!(space.send(&grant).await?, Outcome::Busy { .. }));
        Ok(())
    }

    #[test]
    fn a_directory_opened_before_the_hosts_runtime_starts_reopens_its_spaces() -> HostResult<()> {
        let mut space = Fixture::new()?;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()?;
        runtime.block_on(async {
            let grant = space.grant(5).await?;
            space.fail(&StoreError::WritePoisoned).await?;
            let outcome = space.resend(&grant).await?;
            assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
            Ok(())
        })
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

    /// A session under a delegation goes on while its issuer's home is closed.
    #[tokio::test]
    async fn a_fenced_home_still_answers_for_its_delegations() -> HostResult<()> {
        let (revoked, held) = ([4; 16], [5; 16]);
        let mut space = Fixture::home()?;
        let outcome = space.send(&space.revocation(revoked)?).await?;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        space.fail(&damage()).await?;
        assert!(space.directory.shared.fenced(space.id));
        let answers = |space: &Fixture| (space.revoked(revoked), space.revoked(held));
        assert_eq!(answers(&space), (Some(true), Some(false)));

        // Without what the server knew, the files answer if it can read them.
        let known = &space.directory.shared.revocations_read;
        known.forget(space.id);
        assert_eq!(answers(&space), (Some(true), Some(false)));
        space.obstruct_journal()?;
        known.forget(space.id);
        assert_eq!(answers(&space), (Some(true), None));
        Ok(())
    }

    #[tokio::test]
    async fn a_revocation_that_failed_past_its_commit_holds_while_its_home_is_fenced()
    -> HostResult<()> {
        let (first, revoked, held) = ([4; 16], [5; 16], [6; 16]);
        let mut space = Fixture::home()?;
        // The first event opens the journal, which the next one then finds open.
        let outcome = space.send(&space.revocation(first)?).await?;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        let batch = space.batch()?;
        let journal = rusqlite::Connection::open(space.file("restore")?.with_extension("entries"))?;
        journal.execute_batch(
            "CREATE TRIGGER full BEFORE INSERT ON retries
             BEGIN SELECT RAISE(ABORT,'No space left'); END;",
        )?;
        space.send(&space.revocation(revoked)?).await.unwrap_err();
        assert_eq!(space.batch()?, batch + 1);
        assert!(space.directory.shared.fenced(space.id));
        assert_eq!(space.revoked(revoked), Some(true));
        assert_eq!(space.revoked(held), Some(false));
        Ok(())
    }

    /// The server cannot store a revocation in a fenced home, but it holds the
    /// revocation from then on, and the home stores it when it reopens.
    #[tokio::test]
    async fn a_revocation_sent_to_a_fenced_home_holds_at_once() -> HostResult<()> {
        let link = [4; 16];
        let mut space = Fixture::home()?;
        let batch = space.batch()?;
        let shared = space.directory.shared.clone();
        shared.hold_fences.store(true, Ordering::Relaxed);
        space.fail(&StoreError::WritePoisoned).await?;
        assert_eq!(space.revoked(link), Some(false));
        let event = space.revocation(link)?;
        assert!(matches!(space.send(&event).await?, Outcome::Busy { .. }));
        assert_eq!(space.revoked(link), Some(true));
        assert_eq!(space.batch()?, batch);

        shared.reopen_fenced(shared.turn(space.id).await?);
        assert!(!shared.fenced(space.id));
        let outcome = space.resend(&event).await?;
        assert!(matches!(outcome, Outcome::Committed { .. }), "{outcome:?}");
        assert_eq!(space.batch()?, batch + 1);
        Ok(())
    }
}
