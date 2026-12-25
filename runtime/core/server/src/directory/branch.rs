//! Private directory projections for a branch. Only the core decides whether
//! a branch exists and admits its inputs. A projection at a different log
//! position must never be served as the current branch.

use super::create::Live;
use commonfabric_core_exec::space_instance::{
    AdminError, BranchView, PrincipalId, PrivatePlan, Saved, decode_branch_installation,
};
use commonfabric_core_ir::{
    identity::Id,
    plan::{LineageId, PlanHash},
};
use commonfabric_core_store::{binding::Error, log::LoggedArgument};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

// The owner identifies the instance and, for per-user rows, the principal.
type Candidate = ([u8; 32], u32, [u8; 32]);

#[derive(Serialize, Deserialize, Debug, PartialEq)]
pub(super) struct Version {
    pub lineage: [u8; 32],
    pub hash: [u8; 32],
    pub revision: u64,
    pub bundle: Option<[u8; 32]>,
    pub succession: Vec<u8>,
    pub lock: Option<Vec<u8>>,
    pub executable: Option<Vec<u8>>,
    // The fork image precedes all private installs. Replay restores their imports.
    #[serde(skip)]
    imports: Vec<LoggedArgument>,
}

impl Version {
    pub fn binding_plan(&self) -> (PlanHash, Option<PrivatePlan<'_>>) {
        (
            PlanHash(self.hash),
            self.executable.as_deref().map(|root| PrivatePlan {
                root,
                imports: &self.imports,
            }),
        )
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Image {
    position: usize,
    pub versions: Vec<Version>,
    pub removed: Vec<[u8; 32]>,
    #[serde(skip)]
    pub edits: Vec<super::application::Edit>,
    #[serde(default)]
    pub candidates: BTreeSet<Candidate>,
}

const INVALID: Error = Error::Format("Inconsistent directory branch projection");

impl Live {
    /// Rechecks the creator's live authority on every projection and input.
    pub(super) fn private_branch(&self, peer: &super::Peer, id: u64) -> Option<BranchView> {
        let view = self.branch(peer, id)?;
        (view.created_by == peer.session.principal
            && peer.verified.owner_metadata()
            && peer.verified.live(crate::lifecycle::now()).is_ok())
        .then_some(view)
    }
}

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
                imports: vec![],
            });
        }
        Ok(Self {
            candidates: BTreeSet::new(),
            edits: vec![],
            position: 0,
            versions,
            removed: vec![],
        })
    }

    /// Whether the branch has this top-level instance.
    pub fn holds(&self, live: &Live, branch: &BranchView, id: Id) -> bool {
        !self.removed.contains(id.as_bytes()) && live.core.instance_at(id, branch.base_batch)
    }

    pub fn version(&self, lineage: LineageId) -> Option<&Version> {
        self.versions.iter().find(|v| v.lineage == lineage.0)
    }

    /// The plan that the branch has for a lineage, and its bytes if the space
    /// still holds them.
    pub fn executable(
        &self,
        live: &Live,
        lineage: LineageId,
    ) -> Option<(PlanHash, Option<Vec<u8>>)> {
        let version = self.version(lineage)?;
        let hash = PlanHash(version.hash);
        let stored = || live.core.executable_bytes(hash).ok().flatten();
        Some((hash, version.executable.clone().or_else(stored)))
    }

    pub fn load(live: &Live, branch: BranchView) -> Result<Self, AdminError> {
        let (bytes, events) = live
            .core
            .branch_image(branch.created_by, branch.branch_id)?;
        let mut image: Self = crate::persistence::decode(&bytes).map_err(|_| INVALID)?;
        for (index, event) in events.iter().enumerate() {
            if let Some(installation) = decode_branch_installation(
                Id::from_bytes(live.instance),
                event,
                index,
                |lineage| image.version(lineage).map_or(0, |v| v.revision),
            )? {
                image.install(
                    installation.saved,
                    installation.lock,
                    installation.executable,
                );
                continue;
            }
            match event.target.as_slice() {
                b"cf-space/remove" => image.remove(
                    event
                        .arguments
                        .first()
                        .ok_or(INVALID)?
                        .value
                        .as_slice()
                        .try_into()
                        .map_err(|_| INVALID)?,
                ),
                _ => {
                    if event.outcome.applied()
                        && let [_, .., arg] = event.arguments.as_slice()
                    {
                        if let [_, _, edits, _] = event.arguments.as_slice() {
                            image.edits.extend(
                                crate::persistence::decode::<Vec<super::application::Edit>>(
                                    &edits.value,
                                )
                                .map_err(|_| INVALID)?,
                            );
                        }
                        let keys: Vec<Candidate> =
                            crate::persistence::decode(&arg.value).map_err(|_| INVALID)?;
                        image.candidates.extend(keys);
                    }
                    image.position += 1;
                }
            }
        }
        if image.position != branch.event_count {
            return Err(INVALID.into());
        }
        Ok(image)
    }

    pub fn remove(&mut self, id: [u8; 32]) {
        self.removed.push(id);
        self.position += 1;
    }

    pub fn install(&mut self, saved: Saved, lock: Vec<u8>, executable: PrivatePlan<'_>) {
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
            executable: Some(executable.root.to_vec()),
            imports: executable.imports.to_vec(),
        });
        self.position += 1;
    }
}

/// Scopes retries to one original input on one branch.
pub(super) fn merge_key(
    branch: u64,
    event: &commonfabric_core_store::history::BranchEvent,
) -> Vec<u8> {
    let mut key = b"cf-space/merge/".to_vec();
    key.extend(branch.to_le_bytes());
    key.extend(event.ingress.to_le_bytes());
    key.extend(event.random_seed);
    commonfabric_core_ir::bundle::content_hash(&key).to_vec()
}

#[cfg(test)]
mod storage_tests {
    use super::*;
    use crate::persistence::{decode, encode};

    #[test]
    fn branch_round_trip() {
        let plan = vec![255; 4096];
        let record = Image {
            position: 7,
            versions: vec![Version {
                lineage: [220; 32],
                hash: [221; 32],
                revision: u64::MAX,
                bundle: Some([222; 32]),
                succession: vec![1, 2, 3],
                lock: Some(vec![]),
                executable: Some(plan.clone()),
                imports: vec![],
            }],
            removed: vec![[224; 32]],
            edits: vec![],
            candidates: [([225; 32], 3, [226; 32])].into(),
        };
        let mut bytes = encode(&record).unwrap();
        assert!(bytes.windows(plan.len()).any(|w| w == plan));
        assert!(bytes.windows(32).any(|w| w == [221; 32]));
        let image: Image = decode(&bytes).unwrap();
        assert_eq!(image.versions, record.versions);
        assert_eq!(image.removed, record.removed);
        assert_eq!(image.position, record.position);
        assert_eq!(image.candidates, record.candidates);
        bytes.push(0);
        assert!(decode::<Image>(&bytes).is_err());
    }
}
