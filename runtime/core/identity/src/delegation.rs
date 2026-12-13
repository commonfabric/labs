//! Signed authority follows a chain from the source of access to the signer.
//! All times are Unix milliseconds. Expiry is exclusive.

mod wire;

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
use crate::SigningKey;
use crate::{IdentityError, MAX_DELEGATION_CHAIN_LEN, MlDsa65Did, verify_principal_signature};

type Result<T> = std::result::Result<T, IdentityError>;
use IdentityError::InvalidDelegation as Invalid;

pub type SpaceId = MlDsa65Did;
pub type LineageId = [u8; 32];
pub type DelegationId = [u8; 16];

/// A confidentiality ceiling expressed as a conjunction of user atoms.
/// An empty conjunction admits public data only. RULING-PENDING(IDENT-6)
pub type LabelBound = Vec<MlDsa65Did>;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(u8)]
pub enum Kind {
    Represents = 0,
    ActsFor = 1,
}

/// Wire codes in SPACE-10 order.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
#[repr(u8)]
pub enum Role {
    Sender = 0,
    Reader = 1,
    Writer = 2,
    Owner = 3,
}

/// Finite sets are strictly increasing in wire order.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Covered<T> {
    All,
    Only(Vec<T>),
}

impl<T: Ord> Covered<T> {
    pub fn contains(&self, value: &T) -> bool {
        match self {
            Self::All => true,
            Self::Only(items) => items.binary_search(value).is_ok(),
        }
    }

    fn within(&self, parent: &Self) -> bool {
        match (self, parent) {
            (_, Self::All) => true,
            (Self::All, _) => false,
            (Self::Only(items), _) => items.iter().all(|x| parent.contains(x)),
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Scope {
    pub spaces: Covered<SpaceId>,
    pub role: Role,
    pub verbs: Covered<(LineageId, String)>,
    pub reads: Option<LabelBound>,
    pub further: bool,
}

impl Scope {
    pub const ALL: Self = Self {
        spaces: Covered::All,
        role: Role::Owner,
        verbs: Covered::All,
        reads: None,
        further: true,
    };
}

/// RULING-PENDING(IDENT-6) RULING-PENDING(IDENT-7)
/// Equality is allowed. A finite ceiling may drop confidentiality atoms.
pub fn scope_within(child: &Scope, parent: &Scope) -> bool {
    child.role <= parent.role
        && (!child.further || parent.further)
        && child.spaces.within(&parent.spaces)
        && child.verbs.within(&parent.verbs)
        && parent.reads.as_ref().is_none_or(|bound| {
            child
                .reads
                .as_ref()
                .is_some_and(|atoms| atoms.iter().all(|atom| bound.binary_search(atom).is_ok()))
        })
}

/// RULING-PENDING(IDENT-5) The proof covers every field above it.
#[derive(Clone, Eq, PartialEq)]
pub struct Delegation {
    pub id: DelegationId,
    pub issuer: MlDsa65Did,
    pub delegate: MlDsa65Did,
    pub kind: Kind,
    pub scope: Scope,
    pub not_before: u64,
    pub expires: Option<u64>,
    pub signature: Vec<u8>,
}

impl Delegation {
    /// RULING-PENDING(IDENT-11) Only this exact shape is perpetual.
    pub fn is_control(&self) -> bool {
        self.kind == Kind::Represents && self.scope == Scope::ALL && self.expires.is_none()
    }

    /// Checks the expected profile as well as the signed statement.
    pub fn verify_control(&self, profile: &MlDsa65Did, time: u64) -> Result<()> {
        if !self.is_control() || self.issuer != *profile {
            return Err(Invalid);
        }
        self.verify(time)
    }

    /// RULING-PENDING(IDENT-8) Checks the statement's intrinsic lifetime.
    pub fn holds_at(&self, time: u64) -> bool {
        self.not_before <= time
            && self
                .expires
                .map_or_else(|| self.is_control(), |end| time < end)
    }

    /// Issues a fresh random identifier and signs the resulting statement.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn issue(
        key: &SigningKey,
        delegate: MlDsa65Did,
        kind: Kind,
        scope: Scope,
        not_before: u64,
        expires: Option<u64>,
    ) -> Result<Self> {
        let mut id = [0; 16];
        getrandom::fill(&mut id).map_err(|_| IdentityError::RandomnessUnavailable)?;
        let mut link = Self {
            id,
            issuer: key.did().clone(),
            delegate,
            kind,
            scope,
            not_before,
            expires,
            signature: vec![],
        };
        link.signature = key.try_sign(&link.signing_bytes()?)?.to_vec();
        Ok(link)
    }

    pub fn verify(&self, time: u64) -> Result<()> {
        if !self.holds_at(time) {
            return Err(Invalid);
        }
        verify_principal_signature(
            self.issuer.as_str(),
            &self.signing_bytes()?,
            &self.signature,
        )?;
        Ok(())
    }
}

/// RULING-PENDING(IDENT-18) Revocations are local to one issuer's home.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Target {
    Id(DelegationId),
    Delegate(MlDsa65Did),
}

#[derive(Clone, Eq, PartialEq)]
pub struct Revocation {
    pub issuer: MlDsa65Did,
    pub target: Target,
    pub signature: Vec<u8>,
}

impl Revocation {
    /// A representative supplies its chain separately when recording the proof.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn sign(key: &SigningKey, issuer: MlDsa65Did, target: Target) -> Result<Self> {
        let mut statement = Self {
            issuer,
            target,
            signature: vec![],
        };
        statement.signature = key.try_sign(&statement.signing_bytes())?.to_vec();
        Ok(statement)
    }

    /// Checks authority at recording time. A committed revocation is permanent.
    pub fn verify(
        &self,
        chain: &[Delegation],
        time: u64,
        revoked: impl Fn(&Delegation) -> bool,
    ) -> Result<()> {
        let signer = chain.last().map_or(&self.issuer, |link| &link.delegate);
        let authority = verify_chain(chain, signer, None, time, revoked)?;
        // RULING-PENDING(IDENT-15) RULING-PENDING(IDENT-18)
        if authority.acts_for || authority.principal != self.issuer {
            return Err(Invalid);
        }
        verify_principal_signature(signer.as_str(), &self.signing_bytes(), &self.signature)?;
        Ok(())
    }

    pub fn revokes(&self, link: &Delegation) -> bool {
        self.issuer == link.issuer
            && match &self.target {
                Target::Id(id) => *id == link.id,
                Target::Delegate(key) => *key == link.delegate,
            }
    }
}

/// The actor supplies integrity. The issuer supplies access and the user partition.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Authority {
    pub principal: MlDsa65Did,
    pub issuer: MlDsa65Did,
    pub acts_for: bool,
    pub scope: Scope,
    pub expires: Option<u64>,
}

/// RULING-PENDING(IDENT-4) RULING-PENDING(IDENT-7) RULING-PENDING(IDENT-20)
/// Verifies every link, including unlisted delegations (RULING-PENDING(IDENT-19)).
pub fn verify_chain(
    links: &[Delegation],
    signer: &MlDsa65Did,
    stated: Option<&Scope>,
    time: u64,
    revoked: impl Fn(&Delegation) -> bool,
) -> Result<Authority> {
    if links.len() > MAX_DELEGATION_CHAIN_LEN || links.last().is_some_and(|l| &l.delegate != signer)
    {
        return Err(Invalid);
    }
    // RULING-PENDING(IDENT-9) RULING-PENDING(IDENT-12)
    let issuer = links.first().map_or(signer, |l| &l.issuer);
    let mut principal = issuer;
    let mut acts_for = false;
    let mut scope = &Scope::ALL;
    let mut expires = None;
    let mut expected = issuer;
    for link in links {
        if &link.issuer != expected
            || !scope.further
            || !scope_within(&link.scope, scope)
            || expires.is_some_and(|end| link.expires.is_none_or(|e| e > end))
        {
            return Err(Invalid);
        }
        link.verify(time)?;
        if revoked(link) {
            return Err(Invalid);
        }
        // RULING-PENDING(IDENT-13) A subsequent representative preserves the actor.
        if link.kind == Kind::ActsFor {
            principal = &link.delegate;
            acts_for = true;
        }
        // RULING-PENDING(IDENT-14) Monotonicity makes the last bound effective.
        scope = &link.scope;
        expected = &link.delegate;
        expires = link.expires;
    }
    // RULING-PENDING(IDENT-17) A session scope issues no new delegation.
    if let Some(narrower) = stated {
        narrower.validate()?;
        if !scope_within(narrower, scope) {
            return Err(Invalid);
        }
        scope = narrower;
    }
    Ok(Authority {
        principal: principal.clone(),
        issuer: issuer.clone(),
        scope: scope.clone(),
        acts_for,
        expires,
    })
}
