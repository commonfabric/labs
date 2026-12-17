//! XSPACE-62 active spines and XSPACE-63 arrival-relative frame eligibility.

use crate::directory::wave::MAX_DERIVATION_HOPS;
use commonfabric_core_exec::{mirror::Lease, remote::Key};
use commonfabric_core_ir::plan::UnavailableReason;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_TRACKED_ORIGINS: usize = 64;
pub const WINDOW_MS: u64 = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Origin {
    pub space: Key,
    pub generation: u64,
    pub position: u64,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Topology {
    pub max_upstream_hops: u8,
    pub origins_complete: bool,
    pub upstream_origins: Vec<Origin>,
}

impl Topology {
    pub fn root(origin: Origin) -> Self {
        Self {
            max_upstream_hops: 0,
            origins_complete: true,
            upstream_origins: vec![origin],
        }
    }

    pub(super) fn local(l: &Lease) -> Self {
        Self::root(Origin {
            space: l.source_space,
            generation: l.generation,
            position: l.position,
        })
    }

    pub fn combine(inputs: &[Self]) -> Result<Self, UnavailableReason> {
        let mut origins = BTreeMap::new();
        let mut depth = 0;
        let mut complete = true;
        for t in inputs {
            t.check(&[], [0; 32])?;
            depth = depth.max(t.max_upstream_hops + 1);
            complete &= t.origins_complete;
            for &o in &t.upstream_origins {
                let pos = origins.entry((o.space, o.generation)).or_insert(o);
                *pos = (*pos).min(o);
            }
        }
        let t = Self {
            max_upstream_hops: depth,
            origins_complete: complete && origins.len() <= MAX_TRACKED_ORIGINS,
            upstream_origins: origins.into_values().take(MAX_TRACKED_ORIGINS).collect(),
        };
        t.check(&[], [0; 32])?;
        Ok(t)
    }

    pub fn check(&self, path: &[Key], target: Key) -> Result<(), UnavailableReason> {
        let mut unique = BTreeSet::new();
        if path.len() + self.max_upstream_hops as usize > MAX_DERIVATION_HOPS
            || path.contains(&target)
            || path.iter().any(|id| !unique.insert(*id))
            || self.upstream_origins.len() > MAX_TRACKED_ORIGINS
            || self
                .upstream_origins
                .iter()
                .any(|o| unique.contains(&o.space))
        {
            return Err(UnavailableReason::Error);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PathUpdate {
    pub lease: Key,
    pub target: Key,
    pub visited_path: Vec<Key>,
}

#[derive(Default)]
pub struct Paths {
    active: BTreeSet<Vec<Key>>,
}

impl Paths {
    pub fn attach(
        &mut self,
        path: Vec<Key>,
        target: Key,
        t: &Topology,
    ) -> Result<(), UnavailableReason> {
        t.check(&path, target)?;
        self.active.insert(path);
        Ok(())
    }

    pub(super) fn check(&self, target: Key, t: &Topology) -> Result<(), UnavailableReason> {
        t.check(&[], target)?;
        self.active
            .iter()
            .try_for_each(|path| t.check(path, target))
    }

    pub(super) fn contains(&self, path: &[Key]) -> bool {
        self.active.contains(path)
    }

    pub fn release(&mut self, path: &[Key]) -> bool {
        self.active.remove(path)
    }

    /// Forward every active spine even when a retarget preserves the depth.
    pub fn forward(
        &self,
        local: Key,
        target: Key,
        t: &Topology,
    ) -> Result<Vec<Vec<Key>>, UnavailableReason> {
        self.active
            .iter()
            .map(|path| {
                let mut next = path.clone();
                next.push(local);
                t.check(&next, target)?;
                Ok(next)
            })
            .collect()
    }
}

#[derive(Default)]
pub struct Coalescer {
    mirrors: BTreeMap<Key, Topology>,
    targets: BTreeMap<(Key, u64), (u64, u64)>,
    pending: bool,
}

impl Coalescer {
    pub fn install(&mut self, id: Key, t: Topology) {
        self.mirrors.insert(id, t);
    }
    pub fn release(&mut self, id: Key) {
        self.mirrors.remove(&id);
    }

    pub fn arrive(&mut self, id: Key, t: Topology, stamp: Option<Origin>, arrival_ms: u64) {
        self.install(id, t);
        self.pending = true;
        if let Some(o) = stamp {
            let (pos, _) = self
                .targets
                .entry((o.space, o.generation))
                .or_insert((o.position, arrival_ms.saturating_add(WINDOW_MS)));
            *pos = (*pos).max(o.position);
        }
    }

    /// A frame includes every pending input, so each lagging sibling
    /// gets its own origin's full arrival window.
    pub fn tick(&mut self, now_ms: u64) -> bool {
        if !self.pending
            || self.mirrors.values().any(|t| {
                t.upstream_origins.iter().any(|o| {
                    self.targets
                        .get(&(o.space, o.generation))
                        .is_some_and(|&(p, end)| now_ms < end && p > o.position)
                })
            })
        {
            return false;
        }
        self.targets.clear();
        self.pending = false;
        true
    }
}
