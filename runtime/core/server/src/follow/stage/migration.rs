//! Automatic releases return the directory turn between migration pages.
//! A reviewed call and offline restore already own their destination.

use super::*;
use crate::directory::create::{Lease, Turn};
use commonfabric_core_store::binding::ReleaseMigration;

pub(in crate::directory::follow) enum Destination<'a> {
    Held(&'a mut Live),
    Restored(&'a mut Live),
    Replay(&'a mut SpaceInstance, &'a mut BTreeMap<Hash, Stage>),
    /// The turn is absent while other writers run. The lease keeps the
    /// space from parking meanwhile.
    Automatic {
        turn: Option<Turn>,
        lease: Lease,
    },
}

impl Destination<'_> {
    pub(super) fn live(&mut self) -> HostResult<&mut Live> {
        match self {
            Self::Held(live) | Self::Restored(live) => Ok(live),
            Self::Replay(..) => Err("Merge owns the space writer".into()),
            Self::Automatic { turn, .. } => turn
                .as_mut()
                .and_then(|t| t.slot.live.as_deref_mut())
                .ok_or_else(|| "Space closed during migration".into()),
        }
    }

    /// Gives up the turn, and returns the lease of an automatic release.
    pub(super) fn into_lease(self) -> Option<Lease> {
        match self {
            Self::Automatic { lease, .. } => Some(lease),
            _ => None,
        }
    }

    /// Advances the image past a refusal that an automatic turn recorded.
    pub(super) fn advance_image(&mut self, dir: &Shared) -> HostResult<()> {
        if let Self::Automatic {
            turn: Some(turn), ..
        } = self
            && turn.slot.live.is_some()
        {
            turn.slot.update(|live| live.advance_image(&dir.policy))?;
        }
        Ok(())
    }

    pub(super) fn core(&mut self) -> HostResult<&mut SpaceInstance> {
        match self {
            Self::Replay(core, _) => Ok(core),
            _ => Ok(&mut self.live()?.core),
        }
    }

    fn held(&self) -> Option<SpaceId> {
        match self {
            Self::Held(live) | Self::Restored(live) => Some(live.core.space_id()),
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
        let restored = matches!(self, Self::Restored(_));
        let Some(mut migration) = self
            .core()?
            .begin_release(input, restored)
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
                    let same = current.as_ref().is_some_and(|observed| {
                        exchange::encode(&observed.records) == exchange::encode(&source.records)
                    });
                    if !same {
                        return Err(Restage {
                            newer: current.is_some(),
                        }
                        .into());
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
    Destination::Restored(live).migrate(dir, follow, revision, &input, None)
}

/// A newer observation or a busy source requires a fresh occasion.
#[derive(Debug)]
pub(super) struct Restage {
    /// The source shows other statements or the space runs another plan, so
    /// a new attempt has other work.
    pub(super) newer: bool,
}
impl std::fmt::Display for Restage {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Release observation changed")
    }
}
impl std::error::Error for Restage {}

/// Other writers run between two pages, and so does the sweeper.
#[cfg(test)]
#[tokio::test]
async fn a_space_does_not_park_between_two_pages_of_a_migration() {
    use commonfabric_core_abi::space::{CreateResult, Genesis};

    let root = tempfile::tempdir().unwrap();
    let owner = SigningKey::from_seed(&[10; 32]).did().digest();
    let space = SigningKey::from_seed(&[11; 32]);
    let id = space.did().digest();
    let policy = crate::directory::CreationPolicy {
        default: Some(4),
        ..Default::default()
    };
    let directory = crate::directory::Directory::open(root.path(), policy).unwrap();
    let shared = directory.shared.clone();
    shared
        .following
        .start(
            &shared,
            Arc::new(SigningKey::from_seed(&[13; 32])),
            Weak::new(),
        )
        .unwrap();
    let mut genesis = Genesis {
        space_id: id,
        first_owner: owner,
        created_at_ms: 1,
        root: None,
        space_key: vec![],
        signature: vec![],
    };
    genesis.sign(&space).unwrap();
    let created = directory.create(PrincipalId(owner), &genesis).unwrap();
    assert!(matches!(created, CreateResult::Created { .. }));
    let directory = tokio::task::spawn_blocking(move || {
        let sweep = || directory.park_idle(Duration::ZERO).unwrap();
        let mut turn = shared.blocking_turn(id);
        turn.slot.wake(&shared, id).unwrap();
        let mut dest = Destination::Automatic {
            turn: Some(turn),
            lease: shared.lease(id),
        };
        assert_eq!(dest.interleave(&shared, sweep).unwrap(), 0);
        assert!(dest.live().is_ok());
        drop(dest);
        assert_eq!(sweep(), 1);
        directory
    })
    .await
    .unwrap();
    directory.shutdown().await;
}
