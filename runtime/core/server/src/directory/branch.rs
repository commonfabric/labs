//! Private directory projections for a branch. Only the core decides whether
//! a branch exists and admits its inputs. A projection at a different log
//! position must never be served as the current branch.

use super::create::{Live, replace};
use commonfabric_core_exec::space_instance::{AdminError, BranchView, PrincipalId, Saved};
use commonfabric_core_ir::plan::{LineageId, PlanHash};
use commonfabric_core_store::{binding::Error, sequencer::EventOverlay};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

// The owner identifies the instance and, for per-user rows, the principal.
type Candidate = ([u8; 32], u32, [u8; 32]);

#[derive(Serialize, Deserialize)]
pub(super) struct Version {
    pub lineage: [u8; 32],
    pub hash: [u8; 32],
    pub revision: u64,
    pub bundle: Option<[u8; 32]>,
    pub succession: Vec<u8>,
    pub lock: Option<Vec<u8>>,
    pub executable: Option<Vec<u8>>,
}

#[derive(Serialize, Deserialize)]
pub(super) struct Image {
    position: usize,
    pub versions: Vec<Version>,
    pub removed: Vec<[u8; 32]>,
    #[serde(default)]
    pub candidates: BTreeSet<Candidate>,
    #[serde(default)]
    pending: Option<Vec<Candidate>>,
    #[serde(default)]
    pub has_application_events: bool,
}

const INVALID: Error = Error::Format("Inconsistent directory branch projection");

impl Image {
    pub fn fork(live: &Live, actor: PrincipalId) -> Result<Self, AdminError> {
        let mut versions = vec![];
        for v in live.core.lineages(actor)? {
            let lock = if v.has_bundle {
                live.core.source(actor, v.lineage)?.1.files.map(|f| f.lock)
            } else {
                None
            };
            let mut succession = vec![];
            for s in v.succession {
                succession.extend(s.predecessor.0);
                succession.extend(s.successor.0);
                succession.push(s.same_bundle.into());
            }
            versions.push(Version {
                lineage: v.lineage.0,
                hash: v.plan_hash.0,
                revision: v.revision,
                bundle: v.bundle_id,
                succession,
                lock,
                executable: None,
            });
        }
        Ok(Self {
            candidates: BTreeSet::new(),
            pending: None,
            has_application_events: false,
            position: 0,
            versions,
            removed: vec![],
        })
    }

    pub fn version(&self, lineage: LineageId) -> Option<&Version> {
        self.versions.iter().find(|v| v.lineage == lineage.0)
    }

    pub fn load(live: &Live, branch: BranchView) -> Result<Self, AdminError> {
        let path = live
            .journal
            .with_extension(format!("branch-{}", branch.branch_id));
        let bytes = std::fs::read(path).map_err(|_| INVALID)?;
        let mut image: Self = serde_json::from_slice(&bytes).map_err(|_| INVALID)?;
        if let Some(keys) = image.pending.take()
            && branch.event_count == image.position + 1
        {
            image.candidates.extend(keys);
            image.has_application_events = true;
            image.position += 1;
        }
        if image.position != branch.event_count {
            return Err(INVALID.into());
        }
        Ok(image)
    }

    pub fn save(&self, live: &Live, id: u64) -> Result<(), AdminError> {
        let path = live.journal.with_extension(format!("branch-{id}"));
        replace(&path, &serde_json::to_vec(self).map_err(|_| INVALID)?).map_err(|_| INVALID)?;
        Ok(())
    }

    /// Stages only scan candidates. The branch log determines whether the
    /// append committed and whether each key exists, including tombstones.
    pub fn stage(&mut self, overlay: &EventOverlay) {
        self.pending = Some(
            overlay
                .upserts
                .iter()
                .map(|(key, row)| (row.owner, key.relation.0, row.id))
                .collect(),
        );
    }

    pub fn remove(&mut self, id: [u8; 32]) {
        self.removed.push(id);
        self.position += 1;
    }

    pub fn install(&mut self, saved: Saved, lock: Vec<u8>, executable: Vec<u8>) {
        let mut succession = vec![];
        if let Some(i) = self
            .versions
            .iter()
            .position(|v| v.lineage == saved.lineage.0)
        {
            let before = self.versions.remove(i);
            succession = before.succession;
            if PlanHash(before.hash) != saved.plan_hash {
                succession.extend(before.hash);
                succession.extend(saved.plan_hash.0);
                succession
                    .push((before.bundle.is_some() && before.bundle == saved.bundle_id).into());
            }
        }
        self.versions.push(Version {
            lineage: saved.lineage.0,
            hash: saved.plan_hash.0,
            revision: saved.revision,
            bundle: saved.bundle_id,
            succession,
            lock: Some(lock),
            executable: Some(executable),
        });
        self.position += 1;
    }
}
