//! A leased projection has one consumer scope. A gap suspends delivery until
//! the source repairs the entire missing interval. Release is terminal.

#![cfg(any(feature = "server", not(target_arch = "wasm32")))]

use std::collections::{BTreeMap, BTreeSet};

use commonfabric_core_ir::{identity::Id, plan::FieldId};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityPattern, LabelDictionary, make_principal,
};

use crate::remote::{
    Evidence,
    Failure::{Refusal, Unavailable},
    Key, Missing, Outcome, RemoteRow, RemoteStageResponse,
};

/// A session's authenticated peer, requested resource and viewer grant.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Scope {
    pub grantee: Key,
    pub resource: Key,
    pub grant: Key,
}

/// All terms are supplied by the source and covered by its signature.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Lease {
    pub id: Key,
    pub source_space: Key,
    pub generation: u64,
    pub grantee: Key,
    pub resource: Key,
    pub grant: Key,
    pub projection: Key,
    pub ceiling: Evidence,
    pub issued_at_ms: u64,
    pub expires_at_ms: u64,
    pub skew_allowance_ms: u64,
    pub position: u64,
}

/// Evidence accepted by the transport's verifier for this exact statement.
pub struct VerifiedLease(Lease);

impl Lease {
    /// Requires verification under the authenticated source key at every issue.
    pub fn verify(self, verify_signature: impl FnOnce(&Self) -> bool) -> Outcome<VerifiedLease> {
        if self.issued_at_ms >= self.expires_at_ms || !verify_signature(&self) {
            return Err(Refusal);
        }
        Ok(VerifiedLease(self))
    }

    fn scope(&self) -> Scope {
        Scope {
            grantee: self.grantee,
            resource: self.resource,
            grant: self.grant,
        }
    }

    // RULING-PENDING(XSPACE-21)
    fn live(&self, now: u64) -> bool {
        now.checked_add(self.skew_allowance_ms)
            .is_some_and(|latest| latest >= self.issued_at_ms && latest < self.expires_at_ms)
    }

    fn covers(&self, response: &RemoteStageResponse) -> bool {
        self.source_space == response.source_space
            && self.generation == response.generation
            && self.resource == response.resource
            && self.grant == response.viewer_clearance
            && self.position == response.source_position
            && self.projection == response.projection
    }

    fn extension(&self, next: &Self) -> bool {
        self.id == next.id
            && self.source_space == next.source_space
            && self.generation == next.generation
            && self.scope() == next.scope()
            && self.projection == next.projection
            && self.ceiling == next.ceiling
            && self.skew_allowance_ms == next.skew_allowance_ms
            && next.issued_at_ms >= self.issued_at_ms
            && (next.position > self.position || next.expires_at_ms >= self.expires_at_ms)
    }

    pub(crate) fn check(&self, labels: &Evidence, rows: &[RemoteRow]) -> Outcome<()> {
        let mut dict = LabelDictionary::new();
        let ceiling = dict.intern((*self.ceiling).clone()).map_err(|_| Refusal)?;
        let mut ids = BTreeSet::new();
        if rows
            .iter()
            .any(|row| !ids.insert(row.id) || row.fields.values().any(|f| f.labels.is_empty()))
        {
            return Err(Refusal);
        }
        for label in std::iter::once(labels).chain(rows.iter().flat_map(RemoteRow::evidence)) {
            let value = dict.intern((**label).clone()).map_err(|_| Refusal)?;
            if dict.can_write_ids(&value, &ceiling) != Ok(true) {
                return Err(Refusal);
            }
        }
        Ok(())
    }
}

/// The caller opts in to relying on a lease between source confirmations.
#[derive(Clone, Copy, Default, Eq, PartialEq)]
pub enum Display {
    #[default]
    Disabled,
    WithinLease,
}

/// Current authenticated facts and per-column integrity requirements.
pub struct Reader<'a> {
    pub scope: Scope,
    pub facts: &'a [Atom],
    pub limit: Option<&'a commonfabric_core_kernel::ReadLimit>,
    pub required: &'a BTreeMap<FieldId, Vec<IntegrityPattern>>,
}

/// The unconfirmed position consumed by a read, for the commit freshness fence.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Dependency {
    pub source_space: Key,
    pub generation: u64,
    pub mirror_position: u64,
}

/// A parked view or pending delivery holds only an invalidation token.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Token {
    lease: Key,
    pub dependency: Dependency,
}

#[derive(Debug)]
pub struct Read<'a> {
    pub rows: &'a [RemoteRow],
    pub labels: &'a Evidence,
    pub token: Token,
}

/// Positions index the exported order after each preceding edit.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Edit {
    Put { at: usize, row: Box<RemoteRow> },
    Remove(Id),
}

/// An authenticated push carries a verified lease at its end position.
pub struct Delta<L = VerifiedLease> {
    pub lease: L,
    pub from: u64,
    pub labels: Evidence,
    pub edits: Vec<Edit>,
}

impl Delta<Lease> {
    /// Verifies the source statement after the transport authenticates the push.
    pub fn verify(self, verify_signature: impl FnOnce(&Lease) -> bool) -> Outcome<Delta> {
        Ok(Delta {
            lease: self.lease.verify(verify_signature)?,
            from: self.from,
            labels: self.labels,
            edits: self.edits,
        })
    }
}

/// The provider keeps this cursor while subscribed. On a gap the reading
/// server requests the same operation from its last applied position.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RepairRequest {
    pub previous: Vec<Id>,
    pub lease: Key,
    pub projection: Key,
    pub after: Dependency,
    pub through: u64,
}

impl RepairRequest {
    /// Records the ordered membership and position for the next change.
    pub fn from_image(lease: Key, image: &RemoteStageResponse, through: u64) -> Self {
        Self {
            previous: image.rows.iter().map(|row| row.id).collect(),
            lease,
            projection: image.projection,
            after: Dependency {
                source_space: image.source_space,
                generation: image.generation,
                mirror_position: image.source_position,
            },
            through,
        }
    }
}

/// One subscription to a source export. Dropping the last consumer releases it.
pub struct Mirror {
    lease: Lease,
    image: Option<RemoteStageResponse>,
    gap: Option<u64>,
}

impl Mirror {
    /// Installs only the projection and viewer covered by the signed lease.
    pub fn install(
        lease: VerifiedLease,
        scope: Scope,
        image: RemoteStageResponse,
        now: u64,
    ) -> Outcome<Self> {
        let lease = lease.0;
        if scope != lease.scope() || !lease.covers(&image) {
            return Err(Refusal);
        }
        if !lease.live(now) {
            return Err(Unavailable(Missing::Lease));
        }
        lease.check(&image.labels, &image.rows)?;
        Ok(Self {
            lease,
            image: Some(image),
            gap: None,
        })
    }

    /// Reports retained rows for memory accounting, including during repair.
    pub fn retained_rows(&self) -> usize {
        self.image.as_ref().map_or(0, |image| image.rows.len())
    }

    /// Ends the subscription before the host acknowledges a revocation or release.
    pub fn release(&mut self) {
        self.image = None;
        self.gap = None;
    }

    /// Discards all data covered by the revoked grant.
    pub fn revoke(&mut self, source: Key, grant: Key) -> bool {
        if self.lease.source_space != source || self.lease.grant != grant {
            return false;
        }
        self.release();
        true
    }

    /// Applies a lease-specific revocation before its acknowledgment.
    pub fn revoke_lease(&mut self, source: Key, lease: Key) -> bool {
        if self.lease.source_space != source || self.lease.id != lease {
            return false;
        }
        self.release();
        true
    }

    /// Purges an idle subscription at the lease deadline.
    pub fn expire(&mut self, now: u64) {
        if !self.lease.live(now) {
            self.release();
        }
    }

    fn active(&mut self, now: u64) -> Outcome<()> {
        self.expire(now);
        self.image
            .as_ref()
            .map(|_| ())
            .ok_or(Unavailable(Missing::Lease))
    }

    fn dependency(&self) -> Dependency {
        Dependency {
            source_space: self.lease.source_space,
            generation: self.lease.generation,
            mirror_position: self.lease.position,
        }
    }

    /// Rechecks time and current viewer policy even for a parked view.
    pub fn read(&mut self, reader: &Reader<'_>, now: u64, display: Display) -> Outcome<Read<'_>> {
        self.active(now)?;
        if reader.scope != self.lease.scope() || display != Display::WithinLease {
            return Err(Refusal);
        }
        if self.gap.is_some() {
            return Err(Unavailable(Missing::Gap));
        }
        let image = self.image.as_ref().ok_or(Unavailable(Missing::Lease))?;
        let principal = make_principal((now + self.lease.skew_allowance_ms) / 1000, reader.facts);
        let clearance = Clearance::new(&principal, &[], Default::default(), reader.limit);
        if !clearance.allows(&image.labels) {
            return Err(Refusal);
        }
        for row in &image.rows {
            if !row.evidence().all(|label| clearance.allows(label)) {
                return Err(Refusal);
            }
            for (id, required) in reader.required {
                let Some(field) = row.fields.get(id) else {
                    continue;
                };
                let floor = Clearance::new(&principal, required, Default::default(), reader.limit);
                if !floor.allows(field.labels.first().ok_or(Refusal)?) {
                    return Err(Refusal);
                }
            }
        }
        Ok(Read {
            rows: &image.rows,
            labels: &image.labels,
            token: Token {
                lease: self.lease.id,
                dependency: self.dependency(),
            },
        })
    }

    /// Validates a parked or in-flight result immediately before delivery.
    pub fn resume(
        &mut self,
        token: Token,
        reader: &Reader<'_>,
        now: u64,
        display: Display,
    ) -> Outcome<Read<'_>> {
        let read = self.read(reader, now, display)?;
        if read.token != token {
            return Err(Unavailable(Missing::Obsolete));
        }
        Ok(read)
    }

    /// A heartbeat at a later position also exposes a lost final push.
    pub fn heartbeat(&mut self, next: VerifiedLease, now: u64) -> Outcome<()> {
        self.active(now)?;
        self.check_extension(&next.0, now)?;
        if next.0.position > self.lease.position {
            return self.missing(next.0.position);
        }
        if next.0.position != self.lease.position {
            return Err(Unavailable(Missing::Obsolete));
        }
        self.lease = next.0;
        Ok(())
    }

    fn check_extension(&mut self, next: &Lease, now: u64) -> Outcome<()> {
        if next.generation != self.lease.generation {
            return Err(Unavailable(Missing::Generation));
        }
        if !self.lease.extension(next) {
            return Err(Refusal);
        }
        if !next.live(now) {
            if next.position > self.lease.position {
                self.release();
            }
            return Err(Unavailable(Missing::Lease));
        }
        Ok(())
    }

    fn missing(&mut self, through: u64) -> Outcome<()> {
        self.gap = Some(self.gap.unwrap_or(0).max(through));
        Err(Unavailable(Missing::Gap))
    }

    /// Returns the full high-water mark, including pushes received during repair.
    pub fn repair_request(&self) -> Option<RepairRequest> {
        Some(RepairRequest::from_image(
            self.lease.id,
            self.image.as_ref()?,
            self.gap?,
        ))
    }

    /// Publishes edits and the renewed position atomically.
    pub fn push(&mut self, delta: Delta, now: u64) -> Outcome<()> {
        // RULING-PENDING(XSPACE-22)
        self.active(now)?;
        let next = delta.lease.0;
        self.check_extension(&next, now)?;
        if next.position <= self.lease.position {
            return Err(Unavailable(Missing::Obsolete));
        }
        if self.gap.is_some()
            || delta.from != self.lease.position
            || delta.from.checked_add(1) != Some(next.position)
        {
            return self.missing(next.position);
        }
        self.apply(next, delta.labels, delta.edits)
    }

    /// Only a complete repair through the latest observed position can resume reads.
    pub fn repair(&mut self, delta: Delta, now: u64) -> Outcome<()> {
        self.active(now)?;
        let next = delta.lease.0;
        self.check_extension(&next, now)?;
        if self.gap.is_none_or(|through| next.position < through)
            || delta.from != self.lease.position
        {
            return Err(Unavailable(Missing::Gap));
        }
        self.apply(next, delta.labels, delta.edits)
    }

    fn apply(&mut self, next: Lease, labels: Evidence, edits: Vec<Edit>) -> Outcome<()> {
        self.gap = Some(next.position);
        let image = self.image.as_mut().ok_or(Unavailable(Missing::Lease))?;
        let mut rows = image.rows.clone();
        for edit in edits {
            match edit {
                Edit::Put { at, row } => {
                    if let Some(i) = rows.iter().position(|old| old.id == row.id) {
                        rows.remove(i);
                    }
                    if at > rows.len() {
                        return Err(Refusal);
                    }
                    rows.insert(at, *row);
                }
                Edit::Remove(id) => {
                    let i = rows.iter().position(|row| row.id == id).ok_or(Refusal)?;
                    rows.remove(i);
                }
            }
        }
        next.check(&labels, &rows)?;
        image.rows = rows;
        image.labels = labels;
        image.source_position = next.position;
        self.lease = next;
        self.gap = None;
        Ok(())
    }
}
