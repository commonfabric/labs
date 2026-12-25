//! FOLLOW-56 through FOLLOW-58. The map relates grants across two
//! independent installations. The deprecated lineage keeps its state.

use std::collections::BTreeMap;

use commonfabric_core_store::{
    binding::{self, Writer},
    members::{Members, Role},
    space::follow::{Origin, Settings},
};

use super::*;

/// An owner's explicit apply is required under review or across publishers.
pub enum Apply<'a> {
    Auto,
    Owner(PrincipalId, &'a Members),
}

/// Only the map's typed sink and verb pairs pass between the two plans.
pub struct Replacement<'a> {
    old: &'a ExecutablePlan,
    next: &'a VerifiedPlan<'a>,
    sinks: &'a [(u32, u32)],
    verbs: &'a [(u32, u32)],
    follow: Follow,
    actor: PrincipalId,
    target: Target,
    ingress: Digest,
    evidence: Evidence,
}

impl Publication {
    /// Resolves both ends of a signed map, including the exact numbered
    /// release in the replacement publication and the latest plan at issue.
    /// `old` is the plan that runs, and the hash of the release's plan. They
    /// differ after the server has compiled the release again (LIFE-99).
    pub fn replacement<'a>(
        &'a self,
        follow: Follow,
        at: Occasion,
        apply: Apply<'_>,
        (old, released): (&'a PlanSchema<'_>, PlanHash),
        replacement: &Publication,
        next: &'a VerifiedPlan<'_>,
    ) -> Option<Replacement<'a>> {
        if follow.replacement_applied || !self.current(&follow, at) {
            return None;
        }
        let entry = self
            .0
            .iter()
            .rev()
            .find(|e| matches!(e.declaration, Declaration::Replacement { .. }))?;
        let Declaration::Replacement {
            source,
            lineage,
            publisher,
            number,
            sinks,
            verbs,
        } = &entry.declaration
        else {
            return None;
        };
        let to = replacement.live(*number)?;
        if entry.publisher != follow.target.publisher.0
            || self.release(entry.number)?.plan()? != released.0
            || old.header.lineage.0 != entry.lineage
            || entry.lineage == *lineage
            || next.header.lineage.0 != *lineage
            || next.hash().0 != to.plan()?
            || to.source != *source
            || to.lineage != *lineage
            || to.publisher != *publisher
            || replacement.0.last()?.next != *publisher
            || sinks.iter().any(|&(a, b)| {
                !old.effects.contains_key(&EffectId(a)) || !next.effects.contains_key(&EffectId(b))
            })
            || verbs.iter().any(|&(a, b)| {
                !old.interface.verbs.contains_key(&VerbId(a))
                    || !next.interface.verbs.contains_key(&VerbId(b))
            })
        {
            return None;
        }
        let actor = match apply {
            Apply::Auto
                if follow.settings.mode == Mode::Auto
                    && *publisher == entry.publisher
                    && entry.time.checked_add(follow.settings.hold_ms)? <= at.now_ms =>
            {
                follow.origin.owner
            }
            Apply::Owner(owner, members)
                if crate::space_instance::role(members, owner, false) == Some(Role::Owner) =>
            {
                owner
            }
            _ => return None,
        };
        // RULING-PENDING(LABEL-97). The kernel gates use of this link
        // independently of the paired sink and verb decisions below.
        let evidence = Evidence::Replacement {
            link: SuccessionLink {
                issuer: entry.publisher,
                lineage: entry.lineage,
                from_plan: released.0,
                to_plan: next.hash().0,
            },
            source_space: entry.source,
            installed: Some(installation(follow, at.space)),
            replacement_lineage: *lineage,
        };
        Some(Replacement {
            old,
            next,
            sinks,
            verbs,
            follow,
            actor,
            evidence,
            target: Target {
                lineage: *lineage,
                source_space: *source,
                publisher: PrincipalId(*publisher),
            },
            ingress: content_hash(
                &[
                    b"cf-row/follow/replacement".as_slice(),
                    &follow.follow_id,
                    &entry.digest,
                    &at.staged_revision.to_le_bytes(),
                ]
                .concat(),
            ),
        })
    }
}

impl Replacement<'_> {
    pub fn actor(&self) -> PrincipalId {
        self.actor
    }
    pub fn ingress(&self) -> Digest {
        self.ingress
    }
    pub fn target(&self) -> Target {
        self.target
    }
    pub fn settings(&self) -> Settings {
        self.follow.settings
    }
    pub fn evidence(&self) -> Evidence {
        self.evidence
    }

    /// Returns only the additional bindings. Conflicting concrete sinks
    /// cannot be collapsed into a single binding.
    pub fn bindings<T: Clone + Eq>(
        &self,
        old: &BTreeMap<EffectId, T>,
    ) -> Option<BTreeMap<EffectId, T>> {
        let mut result = BTreeMap::new();
        for &(from, to) in self.sinks {
            if let Some(value) = old.get(&EffectId(from))
                && result
                    .insert(EffectId(to), value.clone())
                    .is_some_and(|v| v != *value)
            {
                return None;
            }
        }
        Some(result)
    }

    /// The original scope is tested at every invocation, including for a
    /// wildcard. The destination must always be a pair in the signed map.
    pub fn admits(&self, lineage: LineageId, scope: VerbScope<'_>, verb: VerbId) -> bool {
        lineage == self.old.header.lineage
            && self.next.interface.verbs.contains_key(&verb)
            && self
                .verbs
                .iter()
                .any(|&(a, b)| b == verb.0 && scope.covers(self.old, VerbId(a)))
    }

    /// Call in the batch installing the replacement plan and its bindings.
    /// The new follow retains the original issuer and terms.
    pub fn record(
        &self,
        writer: &Writer<'_>,
        position: u64,
        recorded_at_ms: i64,
    ) -> binding::Result<Digest> {
        if !writer.has_plan(self.next.hash())? {
            return Err(binding::Error::Format("Missing replacement plan"));
        }
        self.record_generation(writer, position, recorded_at_ms, self.next.hash())
    }

    /// Records the map alongside a private executable generation.
    pub fn record_generation(
        &self,
        writer: &Writer<'_>,
        position: u64,
        recorded_at_ms: i64,
        installed: PlanHash,
    ) -> binding::Result<Digest> {
        if installed != self.next.hash() || writer.is_lineage_followed(self.target.lineage)? {
            return Err(binding::Error::Format("Conflicting replacement plan"));
        }
        writer.mark_replacement_applied(self.follow.follow_id)?;
        writer.record_follow(
            Origin {
                owner: self.follow.origin.owner,
                position,
                recorded_at_ms,
                delegate: None,
            },
            self.target,
            self.follow.settings,
        )
    }
}
