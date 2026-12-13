//! FOLLOW-36 retains identifiers under LIFE-11. References and leases
//! continue to resolve in the original space. Grants remain in its monotone
//! plane and each use still checks the current policy.

use std::collections::BTreeMap;

use commonfabric_core_store::{
    binding::{self, Writer},
    members::{Members, Role},
    space::follow::Status,
};
use commonfabric_core_verify::upgrade::{UpgradeCheckInput, UpgradeRejection, verify_upgrade};

use super::*;

/// The installer and the rule principal have independent access checks.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Installer {
    Principal(PrincipalId),
    Follow(Digest),
}

/// One lineage's installer records. Persist these changes at cutover.
pub type Installers = BTreeMap<RuleId, Installer>;

/// VIEW-67 uses current policy on every firing. Suspension alone does
/// not withdraw the installer. No event with a gesture is a rule firing.
pub fn may_fire(
    installer: Installer,
    principal: PrincipalId,
    has_gesture: bool,
    follows: &[Follow],
    access: impl Fn(PrincipalId) -> bool,
) -> bool {
    !has_gesture
        && access(principal)
        && match installer {
            Installer::Principal(owner) => access(owner),
            Installer::Follow(id) => follows
                .iter()
                .any(|f| f.follow_id == id && f.status == Status::Active),
        }
}

/// Apply with an admitted unfollow. Only rules owned by this particular
/// follow change installer, even if the same lineage is followed again.
pub fn unfollow(
    installers: &mut Installers,
    id: Digest,
    owner: PrincipalId,
    members: &Members,
) -> bool {
    if crate::space_instance::role(members, owner, false) != Some(Role::Owner) {
        return false;
    }
    for installer in installers.values_mut() {
        if *installer == Installer::Follow(id) {
            *installer = Installer::Principal(owner);
        }
    }
    true
}

/// A delegation or verb reference is evaluated against the current verb.
#[derive(Clone, Copy)]
pub enum VerbScope<'a> {
    All,
    Id(VerbId),
    Name(&'a Text),
}

impl VerbScope<'_> {
    pub(super) fn covers(self, plan: &ExecutablePlan, id: VerbId) -> bool {
        plan.interface.verbs.get(&id).is_some_and(|v| match self {
            Self::All => true,
            Self::Id(old) => old == id,
            Self::Name(name) => v.name.current == *name || v.name.former.contains(name),
        })
    }
}

/// A checked same-lineage upgrade. LIFE-11 retains instance IDs, addresses,
/// names, rows and state. Members, invitations, redemptions, delegations,
/// consumed claims and egress records are never rewritten by this operation.
pub struct Carry<'a> {
    prior: &'a VerifiedPlan<'a>,
    next: &'a VerifiedPlan<'a>,
}

impl<'a> Carry<'a> {
    /// Checks the lock, migrations, labels and every local or remote
    /// consumer contract. A follow cannot upgrade a consumer along with it.
    pub fn check(input: &UpgradeCheckInput<'a>) -> Result<Self, UpgradeRejection> {
        verify_upgrade(input)?;
        for contract in input.consumers {
            if !contract.accepts(input.candidate) {
                return Err(UpgradeRejection::ConsumerContractBroken(contract.consumer));
            }
        }
        Ok(Self {
            prior: input.current,
            next: input.candidate,
        })
    }

    /// Checks bound inputs and overrides and advances stored pattern
    /// references in the installation transaction (XSPACE-37, DATA-78).
    pub fn advance(&self, writer: &Writer<'_>) -> binding::Result<()> {
        crate::pattern_refs::upgrade(writer, self.prior, self.next)
    }

    /// New sinks start unbound. Each request still checks the sink ceiling.
    pub fn bindings<T: Clone>(&self, old: &BTreeMap<EffectId, T>) -> BTreeMap<EffectId, T> {
        old.iter()
            .filter(|(id, _)| {
                self.prior.effects.contains_key(id) && self.next.effects.contains_key(id)
            })
            .map(|(&id, value)| (id, value.clone()))
            .collect()
    }

    /// Checks only the verb component. IDENT-14 still applies at invocation.
    pub fn admits(&self, lineage: LineageId, scope: VerbScope<'_>, verb: VerbId) -> bool {
        self.next.header.lineage == lineage
            && scope.covers(self.next, verb)
            && (matches!(scope, VerbScope::All) || scope.covers(self.prior, verb))
    }

    /// Keeps the original installer for each surviving rule. Missing
    /// history fails closed rather than assigning the new installer.
    pub fn installers(&self, old: &Installers, added: Installer) -> Option<Installers> {
        self.next
            .rules
            .keys()
            .map(|&id| {
                let installer = if self.prior.rules.contains_key(&id) {
                    *old.get(&id)?
                } else {
                    added
                };
                Some((id, installer))
            })
            .collect()
    }

    /// FOLLOW-38 binds reviewed evidence to the exact surface displayed.
    pub fn accepts_gesture(&self, reviewed: PlanHash) -> bool {
        reviewed == self.next.hash()
    }
}
