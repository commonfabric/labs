//! Automatic releases return the directory turn between migration pages.
//! A reviewed call and offline restore already own their destination.

use super::*;
use crate::directory::create::{Lease, Turn};
use commonfabric_core_store::binding::ReleaseMigration;

pub(in crate::directory::follow) enum Destination<'a> {
    Held(&'a mut Live),
    Replay(&'a mut SpaceInstance, &'a mut BTreeMap<Hash, Stage>),
    /// The turn is `None` while other writers run. The lease keeps the space
    /// from parking then, which would abandon the migration.
    Automatic {
        turn: Option<Turn>,
        _awake: Lease,
    },
}

impl Destination<'_> {
    pub(super) fn automatic(dir: &Shared, turn: Turn) -> Self {
        Self::Automatic {
            _awake: dir.lease(turn.id),
            turn: Some(turn),
        }
    }

    /// Starts the space's idle time again, because another attempt or the next
    /// release can follow, and the space holds no lease until that begins.
    pub(super) fn active(&mut self) {
        if let Self::Automatic {
            turn: Some(turn), ..
        } = self
        {
            turn.slot.last_activity = std::time::Instant::now();
        }
    }

    pub(super) fn live(&mut self) -> HostResult<&mut Live> {
        match self {
            Self::Held(live) => Ok(live),
            Self::Replay(..) => Err("Merge owns the space writer".into()),
            Self::Automatic { turn, .. } => turn
                .as_mut()
                .and_then(|t| t.slot.live.as_deref_mut())
                .ok_or_else(|| "Space closed during migration".into()),
        }
    }

    pub(super) fn core(&mut self) -> HostResult<&mut SpaceInstance> {
        match self {
            Self::Replay(core, _) => Ok(core),
            _ => Ok(&mut self.live()?.core),
        }
    }

    fn held(&self) -> Option<SpaceId> {
        match self {
            Self::Held(live) => Some(live.core.space_id()),
            Self::Replay(core, _) => Some(core.space_id()),
            Self::Automatic { .. } => None,
        }
    }

    fn interleave<T>(&mut self, dir: &Shared, work: impl FnOnce() -> T) -> HostResult<T> {
        if let Self::Automatic { turn, .. } = self {
            let id = turn.take().ok_or("Missing migration turn")?.id;
            let result = work();
            *turn = Some(acquire_turn(dir, id)?);
            return Ok(result);
        }
        Ok(work())
    }

    pub(super) fn reclaim(&mut self, dir: &Shared, lineage: LineageId) -> HostResult<()> {
        while let Ok(live) = self.live() {
            if !live.core.reclaim_release(lineage)? {
                break;
            }
            self.interleave(dir, || ())?;
        }
        Ok(())
    }

    fn validate(&mut self, f: Follow, revision: u64, generation: u64) -> HostResult<()> {
        if matches!(self, Self::Automatic { .. }) {
            let live = self.live()?;
            if live.generation != generation
                || !live.core.store().list_follows()?.contains(&f)
                || live
                    .core
                    .running(LineageId(f.target.lineage))
                    .map_or(0, |v| v.revision)
                    != revision
            {
                return Err("Release superseded during migration".into());
            }
        }
        Ok(())
    }

    pub(super) fn migrate(
        &mut self,
        dir: &Shared,
        f: Follow,
        revision: u64,
        input: &UpgradeCheckInput<'_>,
        source: Option<&Source<'_>>,
    ) -> HostResult<Option<ReleaseMigration>> {
        let generation = if matches!(self, Self::Automatic { .. }) {
            self.live()?.generation
        } else {
            0
        };
        let Some(mut migration) = self
            .core()?
            .begin_release(input)
            .map_err(|e| format!("guard: {e:?}"))?
        else {
            return Ok(None);
        };
        loop {
            self.interleave(dir, || ())?;
            self.validate(f, revision, generation)?;
            if self
                .core()?
                .migrate_release(&mut migration)
                .map_err(|e| format!("guard: {e:?}"))?
            {
                if let Some(source) = source {
                    let held = self.held();
                    let current =
                        self.interleave(dir, || Source::open_for(dir, Key::from(&f), held))?;
                    if !current.is_some_and(|observed| {
                        exchange::encode(&observed.records) == exchange::encode(&source.records)
                    }) {
                        return Err(Restage.into());
                    }
                    self.validate(f, revision, generation)?;
                    if !self
                        .core()?
                        .migrate_release(&mut migration)
                        .map_err(|e| format!("guard: {e:?}"))?
                    {
                        continue;
                    }
                }
                return Ok(Some(migration.finish()));
            }
        }
    }
}

/// Rebuilds the same comparison from retained lock bytes, without a source.
pub(super) fn restore(
    dir: &Shared,
    live: &mut Live,
    follow: Follow,
    revision: u64,
    old: Option<&commonfabric_core_verify::PlanSchema<'_>>,
    candidate: &commonfabric_core_verify::VerifiedPlan<'_>,
    bytes: &[u8],
) -> HostResult<Option<ReleaseMigration>> {
    let Some(old) = old else { return Ok(None) };

    let previous = lock(
        &live
            .core
            .lineage_lock(candidate.header.lineage)?
            .ok_or("Missing restored lock")?,
    )?;
    let next = lock(bytes)?;
    let previous = previous
        .upgrade_snapshot()
        .map_err(|_| "Invalid restored lock")?;
    let next = next
        .upgrade_snapshot()
        .map_err(|_| "Invalid release lock")?;
    let input = UpgradeCheckInput::new(
        old,
        candidate,
        LockUpgradeInput {
            current: &previous,
            candidate: &next,
        },
    );
    Destination::Held(live).migrate(dir, follow, revision, &input, None)
}

/// A newer observation or a busy source requires a fresh occasion.
#[derive(Debug)]
pub(super) struct Restage;
impl std::fmt::Display for Restage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Release observation changed")
    }
}
impl std::error::Error for Restage {}

#[cfg(test)]
#[tokio::test]
async fn a_space_parks_only_after_its_automatic_upgrade() {
    use crate::directory::{CreationPolicy, Directory};
    use commonfabric_core_abi::space::{CreateResult, Genesis};

    let (owner, space) = (
        SigningKey::from_seed(&[11; 32]),
        SigningKey::from_seed(&[12; 32]),
    );
    let root = tempfile::tempdir().unwrap();
    // The directory's own sweep would run at a time of its own.
    std::fs::write(
        root.path().join("parking.json"),
        r#"{"idle_ms":3600000,"sweep_ms":3600000}"#,
    )
    .unwrap();
    let policy = CreationPolicy {
        default: Some(1),
        ..Default::default()
    };
    let directory = Arc::new(Directory::open(root.path(), policy).unwrap());
    let shared = directory.shared.clone();
    shared
        .following
        .start(
            &shared,
            Arc::new(SigningKey::from_seed(&[13; 32])),
            Weak::new(),
        )
        .unwrap();
    let id = space.did().digest();
    let mut genesis = Genesis {
        space_id: id,
        first_owner: owner.did().digest(),
        created_at_ms: 1,
        root: None,
        space_key: vec![],
        signature: vec![],
    };
    genesis.sign(&space).unwrap();
    let created = directory.create(PrincipalId(genesis.first_owner), &genesis);
    assert!(matches!(created.unwrap(), CreateResult::Created { .. }));

    let host = directory.clone();
    tokio::task::spawn_blocking(move || {
        let park = || host.park_idle(Duration::ZERO).unwrap();
        let turn = acquire_turn(&shared, id).unwrap();
        let mut destination = Destination::automatic(&shared, turn);
        assert_eq!(destination.interleave(&shared, park).unwrap(), 0);
        assert!(destination.live().is_ok());
        drop(destination);
        assert_eq!(park(), 1);
    })
    .await
    .unwrap();
    directory.shutdown().await;
}
