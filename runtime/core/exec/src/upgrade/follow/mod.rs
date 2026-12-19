//! FOLLOW-21 through FOLLOW-38. The host supplies the last source snapshot
//! and the space's current follow while it holds the upgrade writer.

mod carry;
mod identity;
mod migration;
pub use migration::Migration;
mod reach;
mod replacement;

use std::collections::BTreeSet;

use commonfabric_core_ir::{bundle::content_hash, plan::*};
use commonfabric_core_kernel::succession::{Evidence, FollowInstallation, SuccessionLink};
use commonfabric_core_store::{
    events::PrincipalId,
    space::follow::{Follow, Mode, Observation, Target},
};
use commonfabric_core_verify::{PlanSchema, VerifiedPlan};

pub use carry::*;
pub use reach::*;
pub use replacement::*;

type Digest = [u8; 32];

/// Projections supplied by the native identity adapter after FOLLOW-8.
#[doc(hidden)]
pub enum Declaration {
    Release {
        plan: Digest,
        base: u64,
        lock: Digest,
        subplans: Vec<Digest>,
        bundle: Option<Digest>,
    },
    Retract(u64),
    Replacement {
        source: Digest,
        lineage: Digest,
        publisher: Digest,
        number: u64,
        sinks: Vec<(u32, u32)>,
        verbs: Vec<(u32, u32)>,
    },
    Control,
}

/// Authenticated statement fields and the time the source committed them.
#[doc(hidden)]
pub struct PublicationEntry {
    pub source: Digest,
    pub lineage: Digest,
    pub publisher: Digest,
    pub next: Digest,
    pub number: u64,
    pub digest: Digest,
    pub time: u64,
    pub declaration: Declaration,
}

/// Complete publication history, produced by `verify_publication!`.
pub struct Publication(Vec<PublicationEntry>);

/// The revision and clock come from the following space, never the publisher.
#[derive(Clone, Copy, Debug)]
pub struct Occasion {
    pub space: Digest,
    pub staged_revision: u64,
    pub current_revision: u64,
    pub now_ms: u64,
}

/// Material read by hash. The server verifies the plans once before admission.
pub struct Material<'a> {
    pub plan: &'a VerifiedPlan<'a>,
    pub subplans: &'a [PlanHash],
    pub lock: &'a [u8],
    pub bundle: Option<Digest>,
}

/// RULING-PENDING(FOLLOW-28). The proof admits only the upgrade of this
/// lineage to this plan. It supplies no session, gesture or write integrity.
pub struct Admission {
    follow: Follow,
    automatic: bool,
    occasion: Occasion,
    number: u64,
    digest: Digest,
    prior: PlanHash,
    plan: PlanHash,
    reach: Reach,
    difference: Difference,
    predecessor: Option<Digest>,
    bundle: Option<Digest>,
}

/// An admission and its corresponding signed record, returned by
/// `verified_follow_record!` at the native identity boundary.
#[derive(Clone, Copy)]
pub struct VerifiedRecord<'a> {
    pub(super) admission: &'a Admission,
    pub(super) digest: Digest,
}

impl<'a> VerifiedRecord<'a> {
    /// Trusted adapter input after signature and statement comparison.
    #[doc(hidden)]
    pub fn from_verified(admission: &'a Admission, digest: Digest) -> Self {
        Self { admission, digest }
    }
}

impl Publication {
    /// Trusted adapter boundary. Each entry must have passed `verify_statement`.
    #[doc(hidden)]
    pub fn from_verified(entries: Vec<PublicationEntry>) -> Option<Self> {
        (!entries.is_empty()).then_some(Self(entries))
    }

    fn release(&self, number: u64) -> Option<&PublicationEntry> {
        self.0
            .iter()
            .find(|e| e.number == number && matches!(e.declaration, Declaration::Release { .. }))
    }

    fn live(&self, number: u64) -> Option<&PublicationEntry> {
        if self
            .0
            .iter()
            .any(|e| matches!(e.declaration, Declaration::Retract(n) if n == number))
        {
            return None;
        }
        self.release(number)
    }

    fn current(&self, follow: &Follow, occasion: Occasion) -> bool {
        let head = self.0.last().unwrap();
        follow.holds(PrincipalId(head.next))
            && follow.target.lineage == head.lineage
            && follow.target.source_space == head.source
            && occasion.staged_revision == occasion.current_revision
            && if follow.installed_number == 0 {
                follow.installed_digest.is_none()
            } else {
                self.release(follow.installed_number)
                    .is_some_and(|e| Some(e.digest) == follow.installed_digest)
            }
    }

    /// FOLLOW-22. Review mode and explicit apply use the owner's path.
    /// The newest applicable release wins even while its hold is running.
    pub fn admit(
        &self,
        follow: Follow,
        at: Occasion,
        prior: Option<&PlanSchema<'_>>,
        material: Material<'_>,
    ) -> Option<Admission> {
        self.check_release(follow, at, prior, material, None)
    }

    /// A named release still needs the chain, base, revision and material
    /// checks. Its owner supplies authority independently at commit.
    pub fn for_owner(
        &self,
        follow: Follow,
        at: Occasion,
        prior: Option<&PlanSchema<'_>>,
        material: Material<'_>,
        number: u64,
    ) -> Option<Admission> {
        self.check_release(follow, at, prior, material, Some(number))
    }

    fn check_release(
        &self,
        follow: Follow,
        at: Occasion,
        prior: Option<&PlanSchema<'_>>,
        material: Material<'_>,
        owner: Option<u64>,
    ) -> Option<Admission> {
        if !self.current(&follow, at)
            || owner.is_none() && follow.settings.mode != Mode::Auto
            || material.plan.header.lineage.0 != follow.target.lineage
            || prior.is_some_and(|p| p.header.lineage != material.plan.header.lineage)
        {
            return None;
        }
        let retracted: BTreeSet<_> = self
            .0
            .iter()
            .filter_map(|e| match e.declaration {
                Declaration::Retract(n) => Some(n),
                _ => None,
            })
            .collect();
        let target = self.0.iter().rev().find(|e| {
            owner.is_none_or(|n| n == e.number)
                && e.number > follow.installed_number
                && matches!(e.declaration, Declaration::Release { base, .. }
                if base <= follow.installed_number)
                && !retracted.contains(&e.number)
        })?;
        let Declaration::Release {
            plan,
            lock,
            subplans,
            bundle,
            ..
        } = &target.declaration
        else {
            return None;
        };
        let expected_bundle = follow.settings.keeps_source.then_some(*bundle).flatten();
        if target.publisher != follow.target.publisher.0
            || owner.is_none() && target.time.checked_add(follow.settings.hold_ms)? > at.now_ms
            || material.plan.hash().0 != *plan
            || content_hash(material.lock) != *lock
            || material.bundle != expected_bundle
            || !material
                .subplans
                .iter()
                .map(|h| h.0)
                .eq(subplans.iter().copied())
        {
            return None;
        }
        let before = prior
            .map(|p| reach(p))
            .transpose()
            .ok()?
            .unwrap_or_default();
        let reach = reach(material.plan).ok()?;
        let predecessor = self
            .release(target.number.checked_sub(1)?)
            .and_then(|e| e.plan());
        Some(Admission {
            follow,
            automatic: owner.is_none(),
            occasion: at,
            number: target.number,
            digest: target.digest,
            prior: prior.map_or(PlanHash([0; 32]), PlanSchema::hash),
            plan: material.plan.hash(),
            difference: before.difference(&reach),
            reach,
            predecessor,
            bundle: expected_bundle,
        })
    }
}

impl PublicationEntry {
    fn plan(&self) -> Option<Digest> {
        match self.declaration {
            Declaration::Release { plan, .. } => Some(plan),
            _ => None,
        }
    }
}

fn installation(f: Follow, space: Digest) -> FollowInstallation {
    FollowInstallation {
        space,
        source_space: f.target.source_space,
        lineage: f.target.lineage,
        publisher: f.target.publisher.0,
    }
}

impl Admission {
    pub fn automatic(&self) -> bool {
        self.automatic
    }

    /// FOLLOW-27 and LABEL-99 fix attribution at follow creation.
    pub fn actor(&self) -> PrincipalId {
        self.follow.origin.owner
    }
    pub fn follow(&self) -> Follow {
        self.follow
    }
    pub fn space(&self) -> Digest {
        self.occasion.space
    }
    pub fn number(&self) -> u64 {
        self.number
    }
    pub fn digest(&self) -> Digest {
        self.digest
    }
    pub fn prior(&self) -> PlanHash {
        self.prior
    }
    pub fn plan(&self) -> PlanHash {
        self.plan
    }
    pub fn reach(&self) -> &Reach {
        &self.reach
    }
    pub fn difference(&self) -> &Difference {
        &self.difference
    }
    pub fn bundle(&self) -> Option<Digest> {
        self.bundle
    }

    /// Supplies the source observation for the store's atomic advance.
    pub fn observation(&self) -> Observation {
        Observation {
            target: self.follow.target,
            installed_digest: self.follow.installed_digest,
        }
    }

    /// FOLLOW-21 binds duplicate occasions to the same staged revision.
    pub fn ingress(&self) -> Digest {
        content_hash(
            &[
                b"cf-row/follow/release".as_slice(),
                &self.follow.follow_id,
                &self.number.to_le_bytes(),
                &self.occasion.staged_revision.to_le_bytes(),
            ]
            .concat(),
        )
    }

    /// RULING-PENDING(FOLLOW-37). Hash-bound statements require successor trust.
    /// RULING-PENDING(LABEL-97). Record after cutover. The publisher signed
    /// the adjacent releases, even when the installation skipped a release.
    pub fn evidence(&self) -> Option<Evidence> {
        let f = installation(self.follow, self.space());
        Some(Evidence::Release {
            link: SuccessionLink {
                issuer: f.publisher,
                lineage: f.lineage,
                from_plan: self.predecessor?,
                to_plan: self.plan.0,
            },
            source_space: f.source_space,
            installed: Some(f),
        })
    }
}
