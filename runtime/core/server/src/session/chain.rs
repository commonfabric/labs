//! Deployment policy for verified identity statements. Only the server retains
//! the chain. Event checks return provenance for the caller to record on agent writes.

use std::sync::Arc;

use commonfabric_core_abi::session::{Closing, Open, Refused};
use commonfabric_core_exec::roles::{Role, SpaceRoles, role};
use commonfabric_core_identity::{
    Authority, Covered, Delegation, DelegationId, Kind, LineageId, MlDsa65Did, Revocation,
    Role as Ceiling, Scope, SpaceId, Target, verify_chain, verify_principal_signature,
};
use commonfabric_core_kernel::{Atom, Label, is_more_restrictive_cnf};
use commonfabric_core_store::events::PrincipalId;

use crate::{HostResult, protocol::ReasonClass};

/// RULING-PENDING(IDENT-18) The home-space owner supplies a monotone view
/// and appends records outside reversible row history. An unavailable view
/// returns None. Implementations must not call back into the session registry.
pub trait Revocations: Send + Sync {
    fn revoked(&self, issuer: &MlDsa65Did, id: DelegationId, delegate: &MlDsa65Did)
    -> Option<bool>;
    fn record(&self, issuer: &MlDsa65Did, target: &Target) -> HostResult<()>;
}

/// RULING-PENDING(IDENT-8) Explicit per-kind caps in milliseconds.
#[derive(Clone)]
pub struct Policy {
    pub represents_ms: u64,
    pub acts_for_ms: u64,
    pub revocations: Arc<dyn Revocations>,
}

/// Local issuers need no peer registration. Keep each issuer's records
/// separate, including when two issuers use the same delegation ID.
#[derive(Default)]
struct Local(
    std::sync::Mutex<std::collections::BTreeMap<MlDsa65Did, std::collections::BTreeSet<Target>>>,
);

impl Revocations for Local {
    fn revoked(
        &self,
        issuer: &MlDsa65Did,
        id: DelegationId,
        delegate: &MlDsa65Did,
    ) -> Option<bool> {
        let records = self.0.lock().ok()?;
        Some(records.get(issuer).is_some_and(|targets| {
            targets.contains(&Target::Id(id))
                || targets.contains(&Target::Delegate(delegate.clone()))
        }))
    }
    fn record(&self, issuer: &MlDsa65Did, target: &Target) -> HostResult<()> {
        self.0
            .lock()
            .map_err(|_| "Revocation records unavailable")?
            .entry(issuer.clone())
            .or_default()
            .insert(target.clone());
        Ok(())
    }
}

impl Policy {
    pub(super) fn local() -> Self {
        Self {
            represents_ms: 86_400_000,
            acts_for_ms: 3_600_000,
            revocations: Arc::new(Local::default()),
        }
    }

    fn revoked(&self, link: &Delegation) -> bool {
        self.revocations
            .revoked(&link.issuer, link.id, &link.delegate)
            != Some(false)
    }

    fn accepts(&self, link: &Delegation) -> bool {
        let cap = match link.kind {
            Kind::Represents => self.represents_ms,
            Kind::ActsFor => self.acts_for_ms,
        };
        link.expires
            .is_none_or(|end| end.saturating_sub(link.not_before) <= cap)
    }
}

/// RULING-PENDING(IDENT-16) Public provenance of a write made for another.
#[derive(Debug, Eq, PartialEq)]
pub struct Provenance {
    pub issuer: PrincipalId,
    pub delegations: Vec<DelegationId>,
}

/// The reviewed payload comes from the host's resolution of the action.
pub struct Gesture<'a> {
    pub payload: &'a [u8],
    pub proof: &'a [u8],
}

/// The resolved verb and its requirements, supplied by the host at each use.
pub struct Event<'a> {
    pub lineage: LineageId,
    pub export: &'a str,
    pub requires: Role,
    pub reviewed: bool,
    pub evidence: Option<Gesture<'a>>,
}

/// RULING-PENDING(IDENT-12) No serialization or diagnostic dump of the chain.
#[derive(Clone)]
pub struct Verified {
    authority: Authority,
    links: Vec<Delegation>,
    policy: Option<Policy>,
}

/// Verifies the challenge before doing any work on the presented chain.
/// RULING-PENDING(IDENT-4) RULING-PENDING(IDENT-17) RULING-PENDING(IDENT-23)
pub fn verify_open(
    open: &Open,
    challenge: &[u8],
    policy: Option<&Policy>,
    time: u64,
) -> Result<Verified, Refused> {
    let invalid = Refused::Authentication;
    let signer = open.signing_key.parse().map_err(|_| invalid)?;
    verify_principal_signature(&open.signing_key, challenge, &open.signature)
        .map_err(|_| invalid)?;
    let stated = open
        .scope
        .as_deref()
        .map(Scope::decode)
        .transpose()
        .map_err(|_| invalid)?;
    if open.chain.len() > commonfabric_core_identity::MAX_DELEGATION_CHAIN_LEN {
        return Err(invalid);
    }
    let links = open
        .chain
        .iter()
        .map(|bytes| {
            let link = Delegation::decode(bytes).map_err(|_| invalid)?;
            policy
                .filter(|p| p.accepts(&link))
                .map(|_| link)
                .ok_or(invalid)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let authority = verify_chain(&links, &signer, stated.as_ref(), time, |link| {
        policy.is_none_or(|p| p.revoked(link))
    })
    .map_err(|_| invalid)?;
    Ok(Verified {
        authority,
        links,
        policy: policy.cloned(),
    })
}

impl Verified {
    /// RULING-PENDING(IDENT-3) RULING-PENDING(IDENT-9) RULING-PENDING(IDENT-13)
    /// Integrity subject. A represented device is only a signing instrument.
    pub fn principal(&self) -> &MlDsa65Did {
        &self.authority.principal
    }

    /// RULING-PENDING(IDENT-14) The sole source of membership and user rows.
    pub fn access_principal(&self) -> PrincipalId {
        PrincipalId(self.authority.issuer.digest())
    }

    pub fn expires(&self) -> Option<u64> {
        self.authority.expires
    }

    pub(crate) fn unrestricted(&self) -> bool {
        let scope = &self.authority.scope;
        !self.authority.acts_for
            && scope.spaces == Covered::All
            && scope.role == Ceiling::Owner
            && scope.verbs == Covered::All
            && scope.reads.is_none()
    }

    pub(crate) fn acts_for(&self) -> bool {
        self.authority.acts_for
    }

    pub(crate) fn covers(&self, id: &[u8; 32]) -> bool {
        self.authority
            .scope
            .spaces
            .contains(&crate::auth::did(id).parse().expect("canonical DID"))
    }

    pub(crate) fn permits(&self, lineage: LineageId, verb: &str) -> bool {
        self.cap().can_write()
            && self
                .authority
                .scope
                .verbs
                .contains(&(lineage, verb.to_owned()))
    }

    /// Reserved owner metadata is private to the access principal.
    pub(crate) fn owner_metadata(&self) -> bool {
        self.admits_label(&Label {
            confidentiality: vec![vec![Atom::User(self.authority.issuer.to_string())]],
            ..Default::default()
        })
    }

    pub(crate) fn bounded(&self) -> bool {
        self.authority.scope.reads.is_some()
    }

    pub(crate) fn cap(&self) -> Role {
        match self.authority.scope.role {
            Ceiling::Owner => Role::Owner,
            Ceiling::Writer => Role::Writer,
            Ceiling::Reader => Role::Reader,
            Ceiling::Sender => Role::Sender,
        }
    }

    /// RULING-PENDING(IDENT-20) Signatures and scopes are immutable. Recheck
    /// all time intervals and home records at the operation's clock position.
    pub fn live(&self, time: u64) -> Result<(), Closing> {
        for link in &self.links {
            if !link.holds_at(time) || self.policy.as_ref().is_none_or(|p| p.revoked(link)) {
                return Err(Closing::Authority);
            }
        }
        Ok(())
    }

    /// RULING-PENDING(IDENT-14) A delegate's own grants never enter the lookup.
    fn role(&self, space: &SpaceId, members: &SpaceRoles) -> Option<Role> {
        let scope = &self.authority.scope;
        if !scope.spaces.contains(space) {
            return None;
        }
        let cap = self.cap();
        Some(role(self.access_principal(), members)?.min(cap))
    }

    /// RULING-PENDING(IDENT-14) RULING-PENDING(IDENT-17) Applies a ceiling
    /// in addition to the issuer's normal label check on every subscription row.
    pub fn read(
        &self,
        time: u64,
        space: &SpaceId,
        members: &SpaceRoles,
        label: &Label,
        admits: impl FnOnce(PrincipalId, &Label) -> bool,
    ) -> Result<bool, Closing> {
        self.live(time)?;
        if !self.role(space, members).is_some_and(Role::can_read)
            || !admits(self.access_principal(), label)
        {
            return Ok(false);
        }
        Ok(self.admits_label(label))
    }

    pub(crate) fn admits_label(&self, label: &Label) -> bool {
        self.authority.scope.reads.as_ref().is_none_or(|bound| {
            let ceiling: Vec<_> = bound
                .iter()
                .map(|id| vec![Atom::User(id.to_string())])
                .collect();
            is_more_restrictive_cnf(&label.confidentiality, &ceiling)
        })
    }

    /// RULING-PENDING(IDENT-15) RULING-PENDING(IDENT-16) Call at admission
    /// and again in batch order before commit. Store provenance only on success.
    pub fn event(
        &self,
        time: u64,
        space: &SpaceId,
        members: &SpaceRoles,
        event: &Event<'_>,
    ) -> Result<Option<Provenance>, ReasonClass> {
        self.live(time).map_err(|_| ReasonClass::Policy)?;
        // RULING-PENDING(IDENT-9) RULING-PENDING(IDENT-15)
        // Gesture evidence binds the instrument that opened this session.
        if let Some(gesture) = &event.evidence {
            let signer = self
                .links
                .last()
                .map_or(self.principal(), |link| &link.delegate);
            if self.authority.acts_for
                || verify_principal_signature(signer.as_str(), gesture.payload, gesture.proof)
                    .is_err()
            {
                return Err(ReasonClass::Evidence);
            }
        } else if event.reviewed {
            return Err(if self.authority.acts_for {
                ReasonClass::Policy
            } else {
                ReasonClass::Evidence
            });
        }
        let access = self.role(space, members).ok_or(ReasonClass::NotFound)?;
        if access < event.requires.max(Role::Writer)
            || !self
                .authority
                .scope
                .verbs
                .contains(&(event.lineage, event.export.to_owned()))
        {
            return Err(ReasonClass::Policy);
        }
        Ok(self.provenance())
    }

    pub(crate) fn provenance(&self) -> Option<Provenance> {
        self.authority.acts_for.then(|| Provenance {
            issuer: self.access_principal(),
            delegations: self.links.iter().map(|l| l.id).collect(),
        })
    }

    /// RULING-PENDING(IDENT-18) Checks the live issuer session and signature
    /// before handing the monotone record to the home space.
    pub(super) fn revoke(&self, record: &Revocation, time: u64) -> HostResult<()> {
        let policy = self.policy.as_ref().ok_or("Missing revocation provider")?;
        if self.principal() != &record.issuer || !self.unrestricted() {
            return Err("Revocation refused".into());
        }
        record.verify(&self.links, time, |l| policy.revoked(l))?;
        policy.revocations.record(&record.issuer, &record.target)
    }
}

impl super::Lease {
    /// Captures only facts already authenticated by the lease registry.
    pub(crate) fn verified(&self) -> Option<Verified> {
        let registry = self.sessions.0.lock().ok()?;
        let session = registry.sessions.get(&self.token)?;
        session.live(super::now()).ok()?;
        Some(session.verified.clone())
    }
}
