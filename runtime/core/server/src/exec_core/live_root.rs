//! VIEW-93 projection state for one viewer class and maintained window.
//! Writer identity remains local to the core. Only cleared projections enter a delivery.
use crate::protocol::Positions;
use commonfabric_core_kernel::text::Delta;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Projection {
    pub rows: Vec<u8>,
    pub spans: Vec<Delta>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Overlay {
    pub base_positions: Positions,
    pub provisional_rev: u64,
    pub projection: Projection,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Change {
    Provisional(Overlay),
    Sealed {
        positions: Positions,
        promoted_provisional_rev: u64,
    },
    Confirmed {
        positions: Positions,
        projection: Projection,
        remaining: Option<Overlay>,
    },
    Reverted {
        base_positions: Positions,
        provisional_rev: u64,
        remaining: Option<Overlay>,
    },
}

/// Tracks what this subscriber actually holds, independently of the global root.
pub struct Window {
    positions: Positions,
    durable: Projection,
    live: Option<Overlay>,
    revision: u64,
}

impl Window {
    pub fn new(positions: Positions, durable: Projection) -> Self {
        Self::resume(positions, durable, 0)
    }

    pub(crate) fn resume(positions: Positions, durable: Projection, revision: u64) -> Self {
        Self {
            positions,
            durable,
            live: None,
            revision,
        }
    }

    pub(crate) fn revision(&self) -> u64 {
        self.revision
    }

    pub fn first(&self, once: bool) -> (&Projection, Option<&Overlay>) {
        (&self.durable, if once { None } else { self.live.as_ref() })
    }

    fn update(&mut self, projection: Projection) {
        self.revision = self
            .revision
            .checked_add(1)
            .expect("Window revision exhausted");
        self.live = (projection != self.durable).then_some(Overlay {
            base_positions: self.positions,
            provisional_rev: self.revision,
            projection,
        });
    }

    /// Called at the frame tick with the result of the viewer's release check.
    /// A withheld write cannot advance even the viewer's revision counter.
    pub fn apply_provisional(&mut self, cleared: Option<Projection>) -> Option<Change> {
        let projection = cleared?;
        if self.live.as_ref().map_or(&self.durable, |l| &l.projection) == &projection {
            return None;
        }
        self.update(projection);
        Some(
            self.live
                .clone()
                .map_or_else(|| self.reverted(), Change::Provisional),
        )
    }

    /// A delta is relative to the new confirmed image. An unrelated commit
    /// cannot promote a preview even if its encoded bytes happen to match.
    pub(crate) fn rebase(
        &mut self,
        positions: Positions,
        remaining: Option<Projection>,
    ) -> Option<Change> {
        self.positions = positions;
        let previous = self.live.take();
        if let Some(next) = remaining {
            return self.apply_provisional(Some(next));
        }
        previous.map(|_| {
            self.update(self.durable.clone());
            self.reverted()
        })
    }

    /// A confirmed release supplies the rebased projection of any other writers.
    pub fn seal(
        &mut self,
        positions: Positions,
        confirmed: Projection,
        remaining: Option<Projection>,
    ) -> Change {
        let promote = self
            .live
            .take()
            .filter(|l| remaining.is_none() && l.projection == confirmed);
        self.positions = positions;
        self.durable = confirmed;
        if let Some(live) = promote {
            return Change::Sealed {
                positions,
                promoted_provisional_rev: live.provisional_rev,
            };
        }
        if let Some(projection) = remaining {
            self.update(projection)
        }
        Change::Confirmed {
            positions,
            projection: self.durable.clone(),
            remaining: self.live.clone(),
        }
    }

    pub fn revert(&mut self, remaining: Option<Projection>) -> Option<Change> {
        let before = self.live.as_ref().map(|overlay| &overlay.projection);
        if before == remaining.as_ref() {
            return None;
        }
        self.update(remaining.unwrap_or_else(|| self.durable.clone()));
        Some(self.reverted())
    }

    fn reverted(&self) -> Change {
        Change::Reverted {
            base_positions: self.positions,
            provisional_rev: self.revision,
            remaining: self.live.clone(),
        }
    }
}
