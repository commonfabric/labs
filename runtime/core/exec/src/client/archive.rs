//! CONN-22 allows reuse by content hash. The only roots come from a live
//! subscription. An archive has no instance, label, authority or session.
use super::*;
use std::collections::BTreeSet;

const LIMIT: usize = 4 << 20;

type Plans = PlanMap<PlanHash, Rc<InstalledPlan>>;

fn dependencies(plans: &Plans, root: PlanHash) -> Option<BTreeSet<PlanHash>> {
    let mut needed = BTreeSet::from([root]);
    let mut pending = vec![root];
    while let Some(hash) = pending.pop() {
        let plan = plans.get(&hash)?.verified();
        for item in plan.executable().sub_plans.values() {
            if let SubPlanTarget::Plan { hash } = item.target
                && needed.insert(hash)
            {
                pending.push(hash);
            }
        }
    }
    Some(needed)
}

/// The current verifier has checked the exact static imports of this root.
pub struct VerifiedArchive {
    root: PlanHash,
    entries: Vec<(PlanHash, InstalledPlan)>,
}

pub(super) struct Reservation {
    id: u32,
    owner: std::sync::Weak<()>,
    root: PlanHash,
    plans: Plans,
}

impl VerifiedArchive {
    /// Run off the display thread. Nothing enters the live core on a miss.
    pub fn verify(root: [u8; 32], mut bytes: &[u8]) -> Option<Self> {
        if bytes.len() > LIMIT {
            return None;
        }
        let root = PlanHash(root);
        let mut incoming = Vec::new();
        while !bytes.is_empty() {
            if incoming.len() == MAX_PLANS {
                return None;
            }
            let (hash, tail) = bytes.split_first_chunk::<32>()?;
            let (len, tail) = tail.split_first_chunk::<4>()?;
            let (plan, tail) = tail.split_at_checked(u32::from_le_bytes(*len) as usize)?;
            incoming.push(PlanBytes {
                hash: PlanHash(*hash),
                bytes: plan.to_vec(),
            });
            bytes = tail;
        }
        let mut plans = Plans::new();
        install_plans(&mut plans, incoming).ok()?;
        if dependencies(&plans, root)?.len() != plans.len() {
            return None;
        }
        let entries = plans
            .into_iter()
            .map(|(hash, p)| Some((hash, Rc::try_unwrap(p).ok()?)))
            .collect::<Option<_>>()?;
        Some(Self { root, entries })
    }
}

impl BrowserCore {
    /// Encode admitted executables, never unchecked duplicate dictionary entries.
    pub fn archive_mount(&self, id: u32) -> Option<([u8; 32], Vec<u8>)> {
        let root = self.snapshots.get(&id)?.request.plan;
        let mut bytes = Vec::new();
        for hash in dependencies(&self.plans, root)? {
            let frame = encode_executable(self.plans.get(&hash)?.verified().executable()).ok()?;
            if bytes.len() + 36 + frame.len() > LIMIT {
                return None;
            }
            bytes.extend_from_slice(&hash.0);
            bytes.extend_from_slice(&(frame.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&frame);
        }
        Some((root.0, bytes))
    }

    pub fn held_imports(&self, root: [u8; 32]) -> Option<Vec<[u8; 32]>> {
        Some(
            dependencies(&self.plans, PlanHash(root))?
                .into_iter()
                .map(|h| h.0)
                .collect(),
        )
    }

    /// Only one first delivery can reserve an archive at a time. Cancellation
    /// releases the slot without installing anything in the shared plan map.
    pub fn stage_archive(
        &mut self,
        id: u32,
        root: [u8; 32],
        archive: VerifiedArchive,
        owner: &std::sync::Arc<()>,
    ) -> Option<Vec<[u8; 32]>> {
        if root != archive.root.0
            || self
                .archive
                .as_ref()
                .is_some_and(|reservation| reservation.owner.strong_count() != 0)
        {
            return None;
        }
        let additional = archive
            .entries
            .iter()
            .filter(|(h, _)| !self.plans.contains_key(h))
            .count();
        if self.plans.len() + additional > MAX_PLANS {
            return None;
        }
        let hashes = archive.entries.iter().map(|(h, _)| h.0).collect();
        self.archive = Some(Reservation {
            id,
            owner: std::sync::Arc::downgrade(owner),
            root: archive.root,
            plans: archive
                .entries
                .into_iter()
                .map(|(hash, plan)| (hash, Rc::new(plan)))
                .collect(),
        });
        Some(hashes)
    }

    // Keep the reservation intact until every part of the first delivery
    // has passed. A refused baseline can be retried at the same ordinal.
    pub(super) fn include_archive(
        &self,
        id: u32,
        root: PlanHash,
        plans: &mut Plans,
    ) -> Result<(), Refusal> {
        if let Some(saved) = &self.archive
            && saved.id == id
            && saved.root == root
            && saved.owner.upgrade().is_some()
        {
            for (&hash, plan) in &saved.plans {
                if !plans.contains_key(&hash) {
                    plans.insert(hash, Rc::clone(plan));
                }
            }
            if plans.len() > MAX_PLANS {
                return Err(Refusal::Limit);
            }
        }
        Ok(())
    }

    pub(super) fn release_archive(&mut self, id: u32) {
        if self.archive.as_ref().is_some_and(|saved| saved.id == id) {
            self.archive = None;
        }
    }
}
