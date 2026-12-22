//! Signed authority follows a chain from the source of access to the signer.
//! All times are Unix milliseconds. Expiry is exclusive.

pub(crate) mod wire;

#[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
use crate::SigningKey;
use crate::{IdentityError, MAX_DELEGATION_CHAIN_LEN, MlDsa65Did, PublicKey};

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

/// A single read grant presented beside the session chain (IDENT-24).
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ReadsFor;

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
    /// Whether the delegate may reach the issuer's browser hosts (IDENT-6).
    pub browse: bool,
}

impl Scope {
    /// Every space and verb, with the owner role and further delegation: the
    /// scope a control statement and a device's delegation are written with.
    /// It conveys no browsing of its own.
    pub const ALL: Self = Self {
        spaces: Covered::All,
        role: Role::Owner,
        verbs: Covered::All,
        reads: None,
        further: true,
        browse: false,
    };

    /// Everything the issuer's key can do, browsing included: the bound a
    /// chain starts from, and what a control statement conveys (IDENT-11).
    pub const EVERYTHING: Self = Self {
        browse: true,
        ..Self::ALL
    };
}

/// RULING-PENDING(IDENT-6) RULING-PENDING(IDENT-7)
/// Equality is allowed. A finite ceiling may drop confidentiality atoms.
pub fn scope_within(child: &Scope, parent: &Scope) -> bool {
    child.role <= parent.role
        && (!child.further || parent.further)
        && (!child.browse || parent.browse)
        && child.spaces.within(&parent.spaces)
        && child.verbs.within(&parent.verbs)
        && parent.reads.as_ref().is_none_or(|bound| {
            child
                .reads
                .as_ref()
                .is_some_and(|atoms| atoms.iter().all(|atom| bound.binary_search(atom).is_ok()))
        })
}

/// Returns the public key a reader holds for an issuer, where it holds one.
pub type KeyOf<'a> = &'a dyn Fn(&MlDsa65Did) -> Option<PublicKey>;

/// A link in the chain that establishes the session principal.
pub type Delegation = SignedDelegation<Kind>;

/// A person's grant to the profile that acts on the session.
pub type ReadDelegation = SignedDelegation<ReadsFor>;

/// RULING-PENDING(IDENT-5) The issuer signs every field preceding its key.
#[derive(Clone, Eq, PartialEq)]
pub struct SignedDelegation<K> {
    pub id: DelegationId,
    pub issuer: MlDsa65Did,
    pub delegate: MlDsa65Did,
    /// The one server that takes the delegation in a session. A control
    /// statement names none. A record under the purpose
    /// `cf-row/delegation-v2` names none either: it is read where a release
    /// statement or a store carries it, and opens no session.
    pub server: Option<MlDsa65Did>,
    pub kind: K,
    pub scope: Scope,
    pub not_before: u64,
    pub expires: Option<u64>,
    /// The issuer's public key. A verifier derives `issuer` from it.
    pub issuer_key: Box<PublicKey>,
    /// The signature alone, made with that key.
    pub signature: Vec<u8>,
    /// How the record is laid out and signed.
    pub(crate) form: crate::Form,
}

impl<K: wire::WireKind> SignedDelegation<K> {
    /// RULING-PENDING(IDENT-11) Only this exact shape is perpetual.
    pub fn is_control(&self) -> bool {
        self.kind.tag() == Kind::Represents as u8
            && self.scope == Scope::ALL
            && self.expires.is_none()
            && self.server.is_none()
    }

    /// IDENT-30 Whether a session on `server` may present the
    /// delegation. A reader of a signature made under the delegation does not
    /// ask: what was signed stays valid on every server.
    pub fn holds_on(&self, server: &MlDsa65Did) -> bool {
        self.is_control() || self.server.as_ref() == Some(server)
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
    /// `server` is absent for a control statement and for nothing else.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn issue(
        key: &SigningKey,
        delegate: MlDsa65Did,
        server: Option<MlDsa65Did>,
        kind: K,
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
            server,
            kind,
            scope,
            not_before,
            expires,
            issuer_key: Box::new(*key.public_key()),
            signature: vec![],
            form: crate::Form::Current,
        };
        if link.server.is_none() && !link.is_control() {
            return Err(Invalid);
        }
        link.signature = key.try_sign(&link.to_be_signed()?)?.to_vec();
        Ok(link)
    }

    pub fn verify(&self, time: u64) -> Result<()> {
        if !self.holds_at(time) {
            return Err(Invalid);
        }
        crate::verify_record(
            self.form,
            &self.issuer,
            &self.issuer_key,
            &self.to_be_signed()?,
            &self.signature,
        )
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
    /// The signer's public key: the issuer's, or that of the delegate that
    /// signs for it. The signature does not cover it.
    pub key: Box<PublicKey>,
    /// The signature alone.
    pub signature: Vec<u8>,
    /// How the record is laid out and signed.
    pub(crate) form: crate::Form,
}

impl Revocation {
    /// Signs the record with the issuer's key (IDENT-7).
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn sign(key: &SigningKey, issuer: MlDsa65Did, target: Target) -> Result<Self> {
        Self::sign_with_chain(key, issuer, target, &[], 0, |_| false)
    }

    /// Signs with the last live representative of the issuer.
    #[cfg(any(not(target_arch = "wasm32"), feature = "wasm-js"))]
    pub fn sign_with_chain(
        key: &SigningKey,
        issuer: MlDsa65Did,
        target: Target,
        chain: &[Delegation],
        time: u64,
        revoked: impl Fn(&Delegation) -> bool,
    ) -> Result<Self> {
        Self::check_signer(&issuer, key.did(), chain, time, revoked)?;
        let mut statement = Self {
            issuer,
            target,
            key: Box::new(*key.public_key()),
            signature: vec![],
            form: crate::Form::Current,
        };
        statement.signature = key.try_sign(&statement.to_be_signed())?.to_vec();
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
        Self::check_signer(&self.issuer, signer, chain, time, revoked)?;
        crate::verify_record(
            self.form,
            signer,
            &self.key,
            &self.to_be_signed(),
            &self.signature,
        )
    }

    fn check_signer(
        issuer: &MlDsa65Did,
        signer: &MlDsa65Did,
        chain: &[Delegation],
        time: u64,
        revoked: impl Fn(&Delegation) -> bool,
    ) -> Result<()> {
        let authority = verify_chain(chain, signer, None, time, revoked)?;
        // RULING-PENDING(IDENT-15) RULING-PENDING(IDENT-18)
        if authority.acts_for || &authority.principal != issuer {
            return Err(Invalid);
        }
        Ok(())
    }

    pub fn revokes<K>(&self, link: &SignedDelegation<K>) -> bool {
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

/// Additional access for reads only. Rows keep the person's label (IDENT-24).
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ReadAuthority {
    pub reads_for_principal: MlDsa65Did,
    /// Read limits shared by the session and the grant.
    pub scope: Scope,
    /// Exclusive end of the shorter lifetime, in Unix milliseconds.
    pub expires: u64,
}

impl Authority {
    /// Verifies the one-link grant against the live session principal.
    /// The caller checks the person's own access and retains the row label.
    pub fn verify_reads_for(
        &self,
        grant: &ReadDelegation,
        time: u64,
        revoked: impl FnOnce(&ReadDelegation) -> bool,
    ) -> Result<ReadAuthority> {
        if grant.delegate != self.principal || self.expires.is_some_and(|end| time >= end) {
            return Err(Invalid);
        }
        grant.verify(time)?;
        if revoked(grant) {
            return Err(Invalid);
        }
        let expires = grant.expires.ok_or(Invalid)?;
        Ok(ReadAuthority {
            reads_for_principal: grant.issuer.clone(),
            scope: Scope {
                spaces: match intersect(self.scope.spaces.items(), grant.scope.spaces.items()) {
                    Some(spaces) => Covered::Only(spaces),
                    None => Covered::All,
                },
                role: self.scope.role.min(Role::Reader),
                reads: intersect(self.scope.reads.as_deref(), grant.scope.reads.as_deref()),
                verbs: Covered::Only(vec![]),
                further: false,
                browse: false,
            },
            expires: self.expires.map_or(expires, |end| end.min(expires)),
        })
    }
}

/// Intersects canonical sets, where an absent list covers every value.
fn intersect<T: Ord + Clone>(a: Option<&[T]>, b: Option<&[T]>) -> Option<Vec<T>> {
    match (a, b) {
        (Some(a), Some(b)) => Some(
            a.iter()
                .filter(|x| b.binary_search(x).is_ok())
                .cloned()
                .collect(),
        ),
        (set, None) | (None, set) => set.map(<[T]>::to_vec),
    }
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
    let mut scope = &Scope::EVERYTHING;
    let mut expires = None;
    let mut expected = issuer;
    for (index, link) in links.iter().enumerate() {
        if (index != 0 && link.is_control())
            || &link.issuer != expected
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
        scope = if link.is_control() {
            &Scope::EVERYTHING
        } else {
            &link.scope
        };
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
