//! Deployment policy for verified identity statements. Only the server retains
//! the chain. Event checks return provenance for the caller to record on agent writes.

use std::sync::Arc;

use commonfabric_core_abi::session::{Closing, Open, Refused};
use commonfabric_core_abi::space::Genesis;
use commonfabric_core_exec::{
    cfc::{Granted, reader_fact},
    roles::{Role, SpaceMembers, SpaceRoles, role},
};
use commonfabric_core_identity::{
    Authority, Covered, Delegation, DelegationId, KeyOf, Kind, LineageId, MlDsa65Did, PublicKey,
    ReadAuthority, ReadDelegation, Revocation, Role as Ceiling, Scope, SignedDelegation, SpaceId,
    Target, verify_chain, verify_cose, verify_sign1,
};
use commonfabric_core_kernel::{Atom, Label, ReadLimit, is_more_restrictive_cnf};
use commonfabric_core_store::events::PrincipalId;

use crate::{HostResult, protocol::ReasonClass};

/// RULING-PENDING(IDENT-18) The home-space owner supplies a monotone view
/// and appends records outside reversible row history. An unavailable view
/// returns None. Implementations must not call back into the session registry.
/// [`Self::revoked`] can block on I/O that the caller's runtime drives, so a
/// caller holds no lock that a runtime worker could wait for.
pub trait Revocations: Send + Sync {
    /// Whether this provider needs the directory to establish local authority.
    fn local_only(&self) -> bool {
        false
    }

    /// Establishes a missing local Home with the issuer's signed genesis.
    /// Remote revocation providers require an existing authority.
    fn establish_home(&self, _genesis: &Genesis) -> HostResult<()> {
        Err("Home unavailable".into())
    }

    fn revoked(&self, issuer: &MlDsa65Did, id: DelegationId, delegate: &MlDsa65Did)
    -> Option<bool>;

    /// Whether `issuer` has a Home on this server. [`Self::revoked`] can give
    /// no answer for it while the server cannot open or read that Home.
    fn has_home(&self, _issuer: &MlDsa65Did) -> bool {
        false
    }

    fn record(&self, issuer: &MlDsa65Did, target: &Target) -> HostResult<()>;
}

/// The longest lifetime of a delegation of any kind that a server accepts by
/// default, 30 days in milliseconds. A revocation ends a delegation sooner
/// (IDENT-18).
pub const DEFAULT_LIFETIME_MS: u64 = 30 * 86_400_000;

/// RULING-PENDING(IDENT-8) Explicit per-kind caps in milliseconds.
#[derive(Clone)]
pub struct Policy {
    pub represents_ms: u64,
    pub acts_for_ms: u64,
    pub reads_for_ms: u64,
    pub revocations: Arc<dyn Revocations>,
}

/// Local issuers need no peer registration. Keep each issuer's records
/// separate, including when two issuers use the same delegation ID.
#[derive(Default)]
struct Local(
    std::sync::Mutex<std::collections::BTreeMap<MlDsa65Did, std::collections::BTreeSet<Target>>>,
);

impl Revocations for Local {
    fn local_only(&self) -> bool {
        true
    }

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
    pub(crate) fn local() -> Self {
        Self {
            represents_ms: DEFAULT_LIFETIME_MS,
            acts_for_ms: DEFAULT_LIFETIME_MS,
            reads_for_ms: DEFAULT_LIFETIME_MS,
            revocations: Arc::new(Local::default()),
        }
    }

    /// A client can wait for a registered Home whose revocations cannot be
    /// read. A missing Home needs enrollment and a revoked link needs replacing.
    fn check_revocation<K>(&self, link: &SignedDelegation<K>) -> Result<(), Refused> {
        match self
            .revocations
            .revoked(&link.issuer, link.id, &link.delegate)
        {
            Some(false) => Ok(()),
            None if self.revocations.has_home(&link.issuer) => Err(Refused::Unavailable),
            _ => Err(Refused::Authentication),
        }
    }

    /// Whether the revocation of one of `session`'s delegations, or of its
    /// read grant, is on record, so that no later check can accept them.
    /// Unavailable records are no such evidence: they refuse the session for
    /// as long as they are unavailable.
    pub(crate) fn on_record(&self, session: &crate::interconnect::SessionDelegation) -> bool {
        let revoked = |issuer: &MlDsa65Did, id, delegate: &MlDsa65Did| {
            self.revocations.revoked(issuer, id, delegate) == Some(true)
        };
        session
            .chain
            .iter()
            .filter_map(|link| Delegation::decode(link).ok())
            .any(|link| revoked(&link.issuer, link.id, &link.delegate))
            || session
                .reads_for
                .as_ref()
                .and_then(|grant| ReadDelegation::decode(grant).ok())
                .is_some_and(|grant| revoked(&grant.issuer, grant.id, &grant.delegate))
    }

    fn exceeded_lifetime_limit(&self, link: &Delegation) -> Option<u64> {
        let cap = match link.kind {
            Kind::Represents => self.represents_ms,
            Kind::ActsFor => self.acts_for_ms,
        };
        (link.expires?.saturating_sub(link.not_before) > cap).then_some(cap)
    }
}

/// Public provenance of a write made for another.
#[derive(Debug, Eq, PartialEq)]
pub struct Provenance {
    pub issuer: PrincipalId,
    pub delegations: Vec<DelegationId>,
}

/// The reviewed payload comes from the host's resolution of the action.
pub struct Gesture<'a> {
    /// The statement the gesture's signer signed. The signature covers the
    /// `Sig_structure` of a `COSE_Sign1` whose payload is this statement, as
    /// every other signature of the runtime does.
    pub payload: &'a [u8],
    /// The signer's public key. The signature does not cover it.
    pub key: &'a [u8],
    /// The signature alone.
    pub signature: &'a [u8],
}

/// The resolved verb and its requirements, supplied by the host at each use.
pub struct Event<'a> {
    pub lineage: LineageId,
    pub export: &'a str,
    pub requires: Role,
    pub reviewed: bool,
    pub evidence: Option<Gesture<'a>>,
}

/// What a session may do, kept for work that goes on without the session, such as
/// what follows the answer to a request. It is no credential: it holds no key and
/// no signature, and nobody can open a session with it.
pub(crate) struct SessionLimits {
    /// Sessions with the same limits share the name.
    pub name: [u8; 32],
    /// The stored form.
    pub bytes: Vec<u8>,
    stored: StoredLimits,
}

/// A change of the fields needs a new version, because a server that leaves out a
/// limit would allow too much.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLimits {
    /// The person. What they may do when the work runs limits it too.
    issuer: PrincipalId,
    principal: PrincipalId,
    acts_for: bool,
    #[serde(with = "serde_bytes")]
    scope: Vec<u8>,
    stated_reads: bool,
    /// The delegations of the session, from the person to the session.
    links: Vec<StoredLink>,
    /// The grant with which the session could also read as another person. The
    /// work cannot.
    read_grant: Option<DelegationId>,
}

/// What tells whether a delegation has ended or was revoked.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct StoredLink {
    id: DelegationId,
    issuer: PrincipalId,
    delegate: PrincipalId,
    /// Whether the delegate is somebody else, and not a device of the person.
    acts_for: bool,
    expires: Option<u64>,
}

/// Starts the names of limits. The digest of a person's key does not start with
/// it, except by a chance of 2^-64.
const LIMITS: [u8; 8] = *b"\0limits\0";

/// Whether `id` names the limits of a session, and not a session or a person.
pub(crate) fn names_limits(id: &[u8; 32]) -> bool {
    id.starts_with(&LIMITS)
}

impl SessionLimits {
    const VERSION: u8 = 1;

    fn new(stored: StoredLimits) -> Self {
        let mut bytes = vec![Self::VERSION];
        bytes.extend(rmp_serde::to_vec_named(&stored).expect("limits of a session"));
        Self {
            name: Self::name(&bytes),
            bytes,
            stored,
        }
    }

    /// Reads the stored form. Limits that this server cannot read are not known,
    /// and then nothing runs with them. The same holds for the limits of another
    /// name: an earlier server can replace the writer of a waiting change, and
    /// leave the limits of the writer before.
    pub(crate) fn read(name: [u8; 32], bytes: Vec<u8>) -> Option<Arc<Self>> {
        let stored = match bytes.split_first() {
            Some((&Self::VERSION, stored)) => rmp_serde::from_slice(stored).ok(),
            _ => None,
        };
        let Some(stored) = stored else {
            crate::auth::log_error("Unknown form of a session's limits", "Work does not run");
            return None;
        };
        (Self::name(&bytes) == name).then(|| {
            Arc::new(Self {
                name,
                bytes,
                stored,
            })
        })
    }

    fn name(bytes: &[u8]) -> [u8; 32] {
        let mut name = commonfabric_core_identity::sha256(bytes);
        name[..LIMITS.len()].copy_from_slice(&LIMITS);
        name
    }

    /// The delegations to somebody else. What a device of the person began goes on
    /// without the device.
    fn delegations(&self) -> impl Iterator<Item = &StoredLink> {
        self.stored.links.iter().filter(|link| link.acts_for)
    }

    /// Whether `person` has delegated to the session, so that their space knows of
    /// a revocation.
    pub(crate) fn delegated_by(&self, person: &[u8; 32]) -> bool {
        self.delegations().any(|link| link.issuer.0 == *person)
    }

    fn expired(&self, time: u64) -> bool {
        self.delegations()
            .any(|link| link.expires.is_some_and(|end| time >= end))
    }

    /// Whether a delegation was revoked. None if nobody can say.
    fn revoked(&self, policy: Option<&Policy>) -> Option<bool> {
        let mut revoked = Some(false);
        for link in self.delegations() {
            let [issuer, delegate] =
                [link.issuer, link.delegate].map(|id| MlDsa65Did::from_digest(id.0));
            let ask = |p: &Policy| p.revocations.revoked(&issuer, link.id, &delegate);
            match policy.and_then(ask) {
                Some(true) => return Some(true),
                Some(false) => (),
                None => revoked = None,
            }
        }
        revoked
    }
}

/// No serialization or diagnostic dump of the chain.
#[derive(Clone)]
pub struct Verified {
    /// Computed once. None where the session may do all that its person may.
    limits: Arc<std::sync::OnceLock<Option<Arc<SessionLimits>>>>,
    /// The answer of [`SessionLimits::revoked`] where only the limits are left. An
    /// evaluation asks once. The commit checks again before it writes.
    limits_revoked: Arc<std::sync::OnceLock<Option<bool>>>,
    pub(crate) invocation: Arc<std::sync::Mutex<Option<super::interaction::Evidence>>>,
    pub(crate) renders: Arc<std::sync::Mutex<super::interaction::Renders>>,
    pub(crate) live_edits: bool,
    pub(crate) restore_gap: bool,
    pub(crate) mount_reuse: bool,
    /// Whether the client takes a window whose parent has another ordinal.
    pub(crate) mount_moves: bool,
    /// Whether the browser can read the rows that a policy names as removed.
    pub(crate) removed_rows: bool,
    pub(crate) views: commonfabric_core_abi::ViewEncoding,
    /// Whether the browser can show that a sub-pattern is not drawn.
    pub(crate) failed_parts: bool,
    pub(crate) called_values: bool,
    pub(crate) unanswered_events: bool,
    pub(crate) list_reason: bool,
    pub(crate) parts: bool,
    pub(crate) tab_list_changes: bool,
    /// Whether the page learns which views it computes.
    pub(crate) computed_views: bool,
    /// Whether the page decides where the links of these views lead.
    pub(crate) computed_links: bool,
    /// Whether the page computes views from values that the server looked up.
    pub(crate) looked_up_values: bool,
    /// Whether the page draws the files of these views.
    pub(crate) computed_files: bool,
    /// Bytes the transport appends after the directory encodes a description.
    pub(crate) description_suffix_bytes: usize,
    pub(crate) validity: u64,
    pub(crate) interaction: Option<(u16, [u8; 32])>,
    /// The key the client signed its `open` with. A routed session has
    /// one only when it carries a verified [`SessionBinding`]; an unsigned
    /// routed session has none, so nothing it signs verifies here.
    pub(crate) public_key: Option<Arc<commonfabric_core_identity::PublicKey>>,
    redaction: [u8; 32],
    stated_reads: bool,
    entries: Arc<std::sync::Mutex<std::collections::BTreeMap<Label, u32>>>,
    signer: MlDsa65Did,
    authority: Authority,
    read: Option<(ReadDelegation, ReadAuthority)>,
    links: Vec<Delegation>,
    policy: Option<Policy>,
    /// How many firings of rules lead from an act of a person to the request
    /// that the session said it works on (VIEW-70).
    pub(crate) hops: u32,
}

/// The public keys one connection has presented (CONN-8). A later `open` on
/// the connection names its signing key by thumbprint and does not send it
/// again, and a delegation names its issuer by identifier. The server's own
/// key goes the other way once, in the connection's first `welcome`
/// (CONN-9).
#[derive(Clone, Default)]
pub struct Keys {
    presented: std::collections::BTreeMap<MlDsa65Did, PublicKey>,
    /// The identifier of each presented key, by the key's thumbprint.
    thumbprints: std::collections::BTreeMap<[u8; 32], MlDsa65Did>,
    welcomed: bool,
}

impl Keys {
    /// Bounds what one connection makes the server hold.
    const LIMIT: usize = 64;

    fn present(&mut self, key: PublicKey) -> Result<(), Refused> {
        let id = commonfabric_core_identity::did_from_public_key(&key);
        self.thumbprints
            .insert(commonfabric_core_identity::key_thumbprint(&key), id.clone());
        self.presented.insert(id, key);
        if self.presented.len() > Self::LIMIT {
            return Err(Refused::Authentication);
        }
        Ok(())
    }

    fn get(&self, id: &MlDsa65Did) -> Option<PublicKey> {
        self.presented.get(id).copied()
    }

    fn by_thumbprint(&self, thumbprint: &[u8]) -> Option<PublicKey> {
        self.get(self.thumbprints.get(thumbprint)?)
    }

    /// Returns whether the connection has yet to receive a `welcome`, and
    /// records that it now has one.
    pub(super) fn first_welcome(&mut self) -> bool {
        !std::mem::replace(&mut self.welcomed, true)
    }
}

/// Verifies the challenge before doing any work on the presented chain.
/// RULING-PENDING(IDENT-4) RULING-PENDING(IDENT-17)
pub fn verify_open(
    host: &commonfabric_core_identity::SigningKey,
    open: &Open,
    challenge: &[u8],
    policy: Option<&Policy>,
    time: u64,
) -> Result<Verified, Refused> {
    verify_further_open(host, open, &mut Keys::default(), challenge, policy, time)
}

/// Verifies an `open` for a router to attribute a routed session to: only
/// an `open` with no delegation chain and no stated scope, whose signer is
/// the principal acting as itself. `challenge` is the statement the client
/// signed: `open_bytes` of the router's nonce, the identity its `challenge`
/// named and the authority. Returns the principal, which the router stamps
/// on each interconnect stream it opens for the session; the host serves
/// the stream as [`direct`] does.
pub fn verify_routed_open(open: &Open, challenge: &[u8]) -> Result<PrincipalId, Refused> {
    if !open.chain.is_empty() || open.scope.is_some() {
        return Err(Refused::Authentication);
    }
    // With no chain there is no policy to consult and no label to redact.
    // A routed `open` is the first its connection presents, so it carries
    // its key in full.
    let verified = verify_session(
        open,
        None,
        None,
        &mut Keys::default(),
        challenge,
        None,
        None,
        super::now(),
        [0; 32],
    )?;
    Ok(PrincipalId(verified.principal().digest()))
}

/// The session of `principal` acting as itself, as [`verify_routed_open`]
/// verified it: what an `open` signed by `principal` with no delegation
/// chain, no stated scope and no read grant verifies to.
pub(crate) fn direct(
    principal: PrincipalId,
    policy: Option<&Policy>,
    time: u64,
    redaction: [u8; 32],
) -> Result<Verified, Refused> {
    let signer = MlDsa65Did::from_digest(principal.0);
    let authority =
        verify_chain(&[], &signer, None, time, |_| false).map_err(|_| Refused::Authentication)?;
    Ok(Verified {
        limits: Default::default(),
        limits_revoked: Default::default(),
        invocation: Default::default(),
        renders: Default::default(),
        live_edits: false,
        restore_gap: false,
        mount_reuse: false,
        mount_moves: false,
        removed_rows: false,
        views: Default::default(),
        failed_parts: false,
        called_values: false,
        unanswered_events: false,
        list_reason: false,
        parts: false,
        tab_list_changes: false,
        computed_views: false,
        computed_links: false,
        looked_up_values: false,
        computed_files: false,
        description_suffix_bytes: 0,
        validity: 0,
        interaction: None,
        public_key: None,
        redaction,
        stated_reads: false,
        entries: Default::default(),
        signer,
        authority,
        read: None,
        links: vec![],
        policy: policy.cloned(),
        hops: 0,
    })
}

/// The access that a session with these limits had. It does not end with the
/// session, but with its delegation: see [`Verified::live`].
pub(crate) fn limited(
    limits: &Arc<SessionLimits>,
    policy: Option<&Policy>,
    redaction: [u8; 32],
) -> HostResult<Verified> {
    let stored = &limits.stored;
    let direct = direct(stored.issuer, policy, 0, redaction);
    let mut verified = direct.map_err(|_| "Invalid person of a session's limits")?;
    verified.authority.principal = MlDsa65Did::from_digest(stored.principal.0);
    verified.authority.acts_for = stored.acts_for;
    verified.authority.scope = Scope::decode(&stored.scope)?;
    verified.stated_reads = stored.stated_reads;
    verified.limits = Arc::new(Some(limits.clone()).into());
    Ok(verified)
}

/// Verifies an `open` on a connection that has presented `keys`. On success
/// `keys` also holds the keys this `open` presented.
pub fn verify_further_open(
    host: &commonfabric_core_identity::SigningKey,
    open: &Open,
    keys: &mut Keys,
    challenge: &[u8],
    policy: Option<&Policy>,
    time: u64,
) -> Result<Verified, Refused> {
    verify_session(
        open,
        None,
        None,
        keys,
        challenge,
        Some(host.did()),
        policy,
        time,
        *host.redaction_key(),
    )
}

/// On success, `keys` also holds the keys this `open` presented. A refused
/// `open` leaves it as it was.
#[allow(clippy::too_many_arguments)]
pub(super) fn verify_session(
    open: &Open,
    reads_for: Option<&[u8]>,
    home: Option<&Genesis>,
    keys: &mut Keys,
    challenge: &[u8],
    server: Option<&MlDsa65Did>,
    policy: Option<&Policy>,
    time: u64,
    redaction: [u8; 32],
) -> Result<Verified, Refused> {
    let invalid = Refused::Authentication;
    let mut presented = keys.clone();
    let public_key: PublicKey = match open.signing_key.as_slice().try_into() {
        Ok(key) => key,
        Err(_) => presented.by_thumbprint(&open.signing_key).ok_or(invalid)?,
    };
    let signer = verify_sign1(&public_key, challenge, &open.signature).map_err(|_| invalid)?;
    presented.present(public_key)?;
    for key in &open.keys {
        presented.present(key.as_slice().try_into().map_err(|_| invalid)?)?;
    }
    let key_of = |id: &MlDsa65Did| presented.get(id);
    let verified = verify_delegated(
        signer,
        public_key,
        &open.chain,
        open.scope.as_deref(),
        reads_for,
        home,
        Some(&key_of),
        server,
        policy,
        time,
        redaction,
    )?;
    *keys = presented;
    Ok(verified)
}

/// Verifies a chain from `signer`, whose key is `public_key`, to the
/// principal it acts for. With `key_of`, each delegation and the `reads_for`
/// grant come without their issuer's key, as an `open` carries them, and
/// `key_of` gives the key. Without it, each carries its own key, as the
/// interconnect forwards them.
///
/// `server` is the server that the client opened its session on, or none where
/// no delegation is taken. A delegation that names another is refused
/// (IDENT-30), and so is one that names none, except a control statement. The
/// check comes before a space can be created from the genesis that an `open`
/// encloses, so a saved genesis is no use with a delegation refused here.
#[allow(clippy::too_many_arguments)]
pub(crate) fn verify_delegated(
    signer: MlDsa65Did,
    public_key: PublicKey,
    chain: &[Vec<u8>],
    scope: Option<&[u8]>,
    reads_for: Option<&[u8]>,
    home: Option<&Genesis>,
    key_of: Option<KeyOf<'_>>,
    server: Option<&MlDsa65Did>,
    policy: Option<&Policy>,
    time: u64,
    redaction: [u8; 32],
) -> Result<Verified, Refused> {
    let invalid = Refused::Authentication;
    let stated = scope.map(Scope::decode).transpose().map_err(|_| invalid)?;
    if chain.len() > commonfabric_core_identity::MAX_DELEGATION_CHAIN_LEN {
        return Err(invalid);
    }
    let links = chain
        .iter()
        .map(|bytes| {
            let link = match key_of {
                Some(key_of) => Delegation::decode_detached(bytes, key_of),
                None => Delegation::decode(bytes),
            }
            .map_err(|_| invalid)?;
            policy
                .filter(|p| {
                    p.exceeded_lifetime_limit(&link).is_none()
                        && server.is_some_and(|s| link.holds_on(s))
                })
                .map(|_| link)
                .ok_or(invalid)
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(g) = home {
        let [link] = links.as_slice() else {
            return Err(invalid);
        };
        // The delegation has to cover everything the person can do. Whether
        // the device may delegate further makes no difference to the space.
        let owns_all = Scope {
            further: link.scope.further,
            ..Scope::ALL
        };
        if link.kind != Kind::Represents
            || link.expires.is_none()
            || link.scope != owns_all
            || stated.is_some()
            || reads_for.is_some()
            || g.space_id != link.issuer.digest()
            || g.first_owner != g.space_id
        {
            return Err(invalid);
        }
    }
    // The signature checks take a yes-or-no revocation test and stop at
    // its first refusal. Keep the reason for the client that opened the session.
    let refusal = std::cell::Cell::new(invalid);
    let refused = |check| {
        if let Err(reason) = check {
            refusal.set(reason);
            return true;
        }
        false
    };
    let authority = verify_chain(&links, &signer, stated.as_ref(), time, |link| {
        let Some(p) = policy else { return true };
        // The device proof and its one signed link have both passed. Only
        // an unavailable index can need genesis. Always recheck it afterward.
        if let Some(g) = home {
            if let Some(revoked) = p.revocations.revoked(&link.issuer, link.id, &link.delegate) {
                return revoked;
            }
            if p.revocations.establish_home(g).is_err() {
                return true;
            }
        }
        refused(p.check_revocation(link))
    })
    .map_err(|_| refusal.get())?;
    let read = reads_for
        .map(|bytes| {
            let p = policy.ok_or(invalid)?;
            let grant = match key_of {
                Some(key_of) => ReadDelegation::decode_detached(bytes, key_of),
                None => ReadDelegation::decode(bytes),
            }
            .map_err(|_| invalid)?;
            if !server.is_some_and(|s| grant.holds_on(s))
                || grant
                    .expires
                    .ok_or(invalid)?
                    .saturating_sub(grant.not_before)
                    > p.reads_for_ms
            {
                return Err(invalid);
            }
            let mut actor = authority.clone();
            actor.principal = authority.issuer.clone();
            let access = actor
                .verify_reads_for(&grant, time, |g| refused(p.check_revocation(g)))
                .map_err(|_| refusal.get())?;
            Ok((grant, access))
        })
        .transpose()?;
    Ok(Verified {
        limits: Default::default(),
        limits_revoked: Default::default(),
        invocation: Default::default(),
        renders: Default::default(),
        live_edits: false,
        restore_gap: false,
        mount_reuse: false,
        mount_moves: false,
        removed_rows: false,
        views: Default::default(),
        failed_parts: false,
        called_values: false,
        unanswered_events: false,
        list_reason: false,
        parts: false,
        tab_list_changes: false,
        computed_views: false,
        computed_links: false,
        looked_up_values: false,
        computed_files: false,
        description_suffix_bytes: 0,
        validity: 0,
        interaction: None,
        public_key: Some(Arc::new(public_key)),
        redaction,
        stated_reads: stated.is_some_and(|s| s.reads.is_some()),
        entries: Default::default(),
        signer,
        authority,
        read,
        links,
        policy: policy.cloned(),
        hops: 0,
    })
}

/// RULING-PENDING(CLIENT-20) RULING-PENDING(CLIENT-89) The issuer scopes
/// comparisons across devices and delegated sessions. Kernel atom
/// variants have fixed field order and contain no unordered maps.
pub(crate) fn redact_for_viewer(
    mut label: Label,
    viewer: &str,
    reader: Option<&str>,
    secret: &[u8; 32],
) -> Label {
    use hmac::{Hmac, Mac};
    let redact = |atom: &mut Atom| {
        match atom {
            Atom::User(id) | Atom::DisplayableToUser(id)
                if id == viewer || reader == Some(id.as_str()) =>
            {
                return;
            }
            Atom::Expires(_) | Atom::Ttl(_) | Atom::Redacted { .. } | Atom::Caveat { .. } => return,
            _ => {}
        }
        let mut mac = Hmac::<sha2::Sha256>::new_from_slice(secret).expect("fixed key");
        mac.update(b"cf-redacted-atom-v2\0");
        mac.update(&(viewer.len() as u64).to_be_bytes());
        mac.update(viewer.as_bytes());
        mac.update(&[0]);
        mac.update(&serde_json::to_vec(atom).expect("serializable kernel atom"));
        *atom = Atom::Redacted {
            digest: mac.finalize().into_bytes().into(),
        };
    };
    for atom in label.confidentiality.iter_mut().flatten() {
        redact(atom);
    }
    for witness in &mut label.integrity {
        if let commonfabric_core_kernel::IntegrityAtom::PolicyCertified {
            enforcer: Some(atom),
            ..
        } = witness
        {
            redact(atom);
        }
    }
    label
}

impl Verified {
    /// Who may know what made a page show the instance of a subscription.
    pub(crate) fn choice(&self, subscription: u32) -> crate::protocol::Choice {
        self.renders.lock().expect("renders").choice(subscription)
    }

    pub(crate) fn signer(&self) -> &MlDsa65Did {
        &self.signer
    }

    pub(crate) fn redact(&self, label: Label) -> Label {
        // The verified reads-for issuer is already known to the grantee,
        // including on a fallback read from the issuer's home.
        let reader = self
            .read
            .as_ref()
            .map(|(_, r)| r.reads_for_principal.as_str());
        redact_for_viewer(label, self.issuer().as_str(), reader, &self.redaction)
    }

    pub(crate) fn bind_observation(
        &self,
        receipt: &mut commonfabric_core_store::schema::outcome::Outcome,
        label: Label,
    ) {
        use commonfabric_core_store::schema::outcome::Disposition;
        if matches!(receipt.disposition, Disposition::Undisclosed) {
            receipt.observation = None;
        } else if let Some(entry) = self.entry(label) {
            receipt.observation = Some(Box::new(entry));
        } else {
            receipt.withhold();
        }
    }

    // Each logical session numbers only labels it has released. Keep these
    // entries separate from the projection dictionary's store class IDs.
    pub(crate) fn entry(
        &self,
        label: Label,
    ) -> Option<commonfabric_core_store::schema::outcome::ObservationLabel> {
        let label = self.redact(label);
        let mut entries = self.entries.lock().ok()?;
        let id = if let Some(id) = entries.get(&label) {
            *id
        } else {
            if entries.len() >= 65536 {
                return None;
            }
            let id = 0x8000_0000 + entries.len() as u32;
            entries.insert(label.clone(), id);
            id
        };
        Some(commonfabric_core_store::schema::outcome::ObservationLabel { id, label })
    }

    // RULING-PENDING(IDENT-26) The verified scope already intersects every
    // link. An empty conjunction adds no confidentiality to an argument.
    pub(crate) fn write_bound(&self) -> Option<Label> {
        let reads = self.authority.scope.reads.as_ref()?;
        (self.stated_reads && self.acts_for() && !reads.is_empty()).then(|| Label {
            confidentiality: Self::ceiling(reads),
            ..Default::default()
        })
    }
    fn ceiling(reads: &[MlDsa65Did]) -> commonfabric_core_kernel::Confidentiality {
        reads
            .iter()
            .map(|id| vec![Atom::User(id.to_string())])
            .collect()
    }

    /// RULING-PENDING(IDENT-3)
    /// Integrity subject. A represented device is only a signing instrument.
    pub fn principal(&self) -> &MlDsa65Did {
        &self.authority.principal
    }

    /// RULING-PENDING(IDENT-14) The sole source of membership and user rows.
    pub fn access_principal(&self) -> PrincipalId {
        PrincipalId(self.authority.issuer.digest())
    }

    /// The acting person's DID (the issuer on an `acts-for` session).
    pub(crate) fn issuer(&self) -> &MlDsa65Did {
        &self.authority.issuer
    }

    pub fn expires(&self) -> Option<u64> {
        self.read
            .as_ref()
            .map(|(_, r)| r.expires)
            .or(self.authority.expires)
    }

    pub(crate) fn reader(&self, space: &[u8; 32]) -> Option<PrincipalId> {
        let (_, read) = self.read.as_ref()?;
        (read.scope.role >= Ceiling::Reader
            && read
                .scope
                .spaces
                .contains(&crate::auth::did(space).parse().ok()?))
        .then(|| PrincipalId(read.reads_for_principal.digest()))
    }

    /// Digest of everything that limits what this session may read. It is
    /// equal for two sessions only if they hold the same delegations.
    pub(crate) fn read_authority(&self) -> HostResult<[u8; 32]> {
        let mut bytes = vec![self.cap() as u8];
        let mut part = |part: &[u8]| {
            bytes.extend((part.len() as u64).to_be_bytes());
            bytes.extend(part);
        };
        part(self.signer.as_str().as_bytes());
        part(self.authority.principal.as_str().as_bytes());
        match &self.authority.scope.reads {
            Some(reads) => reads.iter().for_each(|id| part(id.as_str().as_bytes())),
            None => part(b"all"),
        }
        for link in &self.links {
            part(&link.encode()?);
        }
        if let Some((grant, _)) = &self.read {
            part(b"reads-for");
            part(&grant.encode()?);
        }
        Ok(commonfabric_core_identity::sha256(&bytes))
    }

    /// The reader whose completed rule evaluations this session may reuse.
    /// A grant belongs only to the live session. Its answers can differ from
    /// those of a later evaluation that keeps the limits without that grant.
    pub(crate) fn rule_reader(&self) -> HostResult<PrincipalId> {
        if self.has_read_grant() {
            return Ok(PrincipalId(SessionLimits::name(&self.read_authority()?)));
        }
        Ok(self.limits().map_or_else(
            || self.access_principal(),
            |limits| PrincipalId(limits.name),
        ))
    }

    pub(crate) fn has_read_grant(&self) -> bool {
        self.read.is_some()
    }

    pub(crate) fn read_home(&self) -> Option<PrincipalId> {
        self.reader(&self.read.as_ref()?.1.reads_for_principal.digest())
    }

    pub(crate) fn admits_read_label(&self, label: &Label) -> bool {
        self.read
            .as_ref()
            .is_some_and(|(_, r)| Self::within(&r.scope, label))
    }

    pub(crate) fn chain(&self) -> &[Delegation] {
        &self.links
    }

    /// The limits of this session, or None if it may do all that its person may.
    /// The device of a person may do as much as they do (IDENT-10), and a session
    /// that may also read as another person may do more (IDENT-24).
    pub(crate) fn limits(&self) -> Option<&Arc<SessionLimits>> {
        let limits = || {
            if self.unrestricted() {
                return None;
            }
            let digest = |id: &MlDsa65Did| PrincipalId(id.digest());
            let scope = self.authority.scope.encode();
            Some(Arc::new(SessionLimits::new(StoredLimits {
                issuer: self.access_principal(),
                principal: digest(self.principal()),
                acts_for: self.acts_for(),
                scope: scope.expect("the scope of a verified session"),
                stated_reads: self.stated_reads,
                links: Vec::from_iter(self.links.iter().map(|link| StoredLink {
                    id: link.id,
                    issuer: digest(&link.issuer),
                    delegate: digest(&link.delegate),
                    acts_for: link.kind == Kind::ActsFor,
                    expires: link.expires,
                })),
                read_grant: self.read.as_ref().map(|(grant, _)| grant.id),
            })))
        };
        self.limits.get_or_init(limits).as_ref()
    }

    /// The delegate of the last link, also where only the limits are left.
    pub(crate) fn last_delegate(&self) -> Option<PrincipalId> {
        match self.links.last() {
            Some(link) => Some(PrincipalId(link.delegate.digest())),
            None => Some(self.limits()?.stored.links.last()?.delegate),
        }
    }

    pub(crate) fn publish(&self, record: &Revocation) -> HostResult<()> {
        self.policy
            .as_ref()
            .ok_or("Missing revocation provider")?
            .revocations
            .record(&record.issuer, &record.target)
    }

    pub(crate) fn revoked(&self, link: &Delegation) -> bool {
        self.policy
            .as_ref()
            .is_none_or(|p| p.check_revocation(link).is_err())
    }

    /// Whether one of `revocations` revokes a link of the chain or the read
    /// grant.
    pub(crate) fn revoked_by(&self, revocations: &[Revocation]) -> bool {
        revocations.iter().any(|revocation| {
            self.links.iter().any(|link| revocation.revokes(link))
                || self
                    .read
                    .as_ref()
                    .is_some_and(|(grant, _)| revocation.revokes(grant))
        })
    }

    pub(crate) fn accepts(&self, link: &Delegation) -> bool {
        self.delegation_limit(link)
            .is_ok_and(|limit| limit.is_none())
    }

    /// Returns the cap in milliseconds if the link exceeds it. A server
    /// without a delegation policy accepts no link.
    pub(crate) fn delegation_limit(&self, link: &Delegation) -> Result<Option<u64>, ReasonClass> {
        let policy = self.policy.as_ref().ok_or(ReasonClass::Policy)?;
        Ok(policy.exceeded_lifetime_limit(link))
    }

    /// What an answer tells this session of the lists of its tab.
    pub(crate) fn told(&self) -> commonfabric_core_exec::client::Told {
        use commonfabric_core_exec::client::Told;
        match self.tab_list_changes {
            true if self.unrestricted() && !self.has_read_grant() => Told::Places,
            true => Told::Rows,
            false => Told::Nothing,
        }
    }

    /// Creating a space makes the principal its first owner. The new space
    /// must already be in scope before it has a member list.
    pub(crate) fn permits_creation(&self) -> bool {
        let scope = &self.authority.scope;
        scope.spaces == Covered::All && scope.role == Ceiling::Owner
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
        self.permits_role(lineage, verb, Role::Writer)
    }

    /// Checks the verb and its minimum role against this delegation.
    pub(crate) fn permits_role(&self, lineage: LineageId, verb: &str, required: Role) -> bool {
        self.cap() >= required
            && self
                .authority
                .scope
                .verbs
                .contains(&(lineage, verb.to_owned()))
    }

    /// Reserved owner metadata is private to the access principal. The same
    /// test covers what that principal's home space governs, since a home's
    /// owner is always one of its readers.
    pub(crate) fn owner_metadata(&self) -> bool {
        self.admits_label(&Label {
            confidentiality: vec![vec![Atom::User(self.authority.issuer.to_string())]],
            ..Default::default()
        })
    }

    /// Whether the read delegation admits what the person's home governs.
    pub(crate) fn admits_read_home(&self) -> bool {
        self.read.as_ref().is_some_and(|(_, r)| {
            r.scope
                .reads
                .as_ref()
                .is_none_or(|bound| bound.contains(&r.reads_for_principal))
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

    /// Narrows the session to reading, whatever its principal may do.
    pub(crate) fn capped_at_reader(mut self) -> Self {
        let role = &mut self.authority.scope.role;
        *role = (*role).min(Ceiling::Reader);
        self.limits = Default::default();
        self
    }

    /// RULING-PENDING(IDENT-20) Signatures and scopes are immutable. Recheck
    /// all time intervals and home records at the operation's clock position.
    pub fn live(&self, time: u64) -> Result<(), Closing> {
        self.check_live(time).map_err(|_| Closing::Authority)
    }

    /// The last check before welcome can find a Home unavailable even if
    /// the server could read it when it checked the signatures.
    pub(super) fn check_live(&self, time: u64) -> Result<(), Refused> {
        let invalid = Refused::Authentication;
        if let Some((grant, _)) = &self.read {
            if !grant.holds_at(time) {
                return Err(invalid);
            }
            self.policy
                .as_ref()
                .ok_or(invalid)?
                .check_revocation(grant)?;
        }
        for link in &self.links {
            if !link.holds_at(time) {
                return Err(invalid);
            }
            self.policy
                .as_ref()
                .ok_or(invalid)?
                .check_revocation(link)?;
        }
        // RULING-PENDING(IDENT-20) Work that goes on without its session ends with
        // the session's delegation.
        if self.kept_withdrawn(time) != Some(false) {
            return Err(invalid);
        }
        Ok(())
    }

    /// Restored work can begin on a connector answer or while a space opens.
    /// A revocation can arrive during either evaluation. Check the home record
    /// again when the sequencer decides the write. None means the home
    /// cannot answer and the event must wait.
    pub(crate) fn live_at_commit(&self, time: u64) -> Option<bool> {
        if self.live(time).is_err() {
            return (!self.undecided(time)).then_some(false);
        }
        if self.links.is_empty()
            && let Some(Some(limits)) = self.limits.get()
        {
            return limits.revoked(self.policy.as_ref()).map(|revoked| !revoked);
        }
        Some(true)
    }

    /// Whether this stands for a session that has ended, and nobody can say now
    /// whether its delegation was revoked. The work then waits.
    pub(crate) fn undecided(&self, time: u64) -> bool {
        self.kept_withdrawn(time).is_none()
    }

    /// Whether a delegation has ended or was revoked, where only the limits are
    /// left. None if nobody can say. A session itself has the links.
    fn kept_withdrawn(&self, time: u64) -> Option<bool> {
        match self.limits.get() {
            Some(Some(limits)) if self.links.is_empty() => {
                if limits.expired(time) {
                    return Some(true);
                }
                let revoked = || limits.revoked(self.policy.as_ref());
                *self.limits_revoked.get_or_init(revoked)
            }
            _ => Some(false),
        }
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
        mut admits: impl FnMut(PrincipalId, &Label) -> bool,
    ) -> Result<bool, Closing> {
        self.live(time)?;
        if self.role(space, members).is_some_and(Role::can_read)
            && self.admits_space(members)
            && self.admits_label(label)
            && admits(self.access_principal(), label)
        {
            return Ok(true);
        }
        Ok(self.reader(&space.digest()).is_some_and(|person| {
            role(person, members).is_some_and(Role::can_read)
                && self.admits_read_space(members)
                && self.admits_read_label(label)
                && admits(person, label)
        }))
    }

    /// Whether the stated bound admits what the space governs: data written
    /// with no label, which has no class for [`Self::admits_label`] to test
    /// (D38, IDENT-17). Every release from a space makes both tests.
    pub(crate) fn admits_space(&self, members: &impl SpaceMembers) -> bool {
        Self::bound_admits_space(&self.authority.scope, self.access_principal(), members)
    }

    /// The same test under the bound of a read delegation.
    pub(crate) fn admits_read_space(&self, members: &impl SpaceMembers) -> bool {
        self.read.as_ref().is_some_and(|(_, r)| {
            let person = PrincipalId(r.reads_for_principal.digest());
            Self::bound_admits_space(&r.scope, person, members)
        })
    }

    // The space's label is one clause: its readers, and the viewer, who can be
    // a `sender` shown its own outcomes (SHARE-15). It flows to the bound when
    // everyone reads the space, or when the bound names one of those principals.
    fn bound_admits_space(scope: &Scope, viewer: PrincipalId, members: &impl SpaceMembers) -> bool {
        scope.reads.as_ref().is_none_or(|bound| {
            members.everyone_reads()
                || bound.iter().any(|id| {
                    let id = PrincipalId(id.digest());
                    id == viewer || members.role_of(id).is_some_and(Role::can_read)
                })
        })
    }

    /// The limit that the session states for what it reads in a space (IDENT-17):
    /// what each person whom it names is there.
    pub(crate) fn limit(&self, space: [u8; 32], members: &SpaceRoles) -> Option<ReadLimit> {
        Self::named(&self.authority.scope, space, members)
    }

    /// The limit under which this session reads as `person`, who is its own person or
    /// the one of its grant. It knows the persons by name only, which is all that a
    /// label without a policy asks for.
    pub(crate) fn limit_as(&self, person: PrincipalId) -> Option<ReadLimit> {
        let scope = match &self.read {
            Some((_, read))
                if person != self.access_principal()
                    && person == PrincipalId(read.reads_for_principal.digest()) =>
            {
                &read.scope
            }
            _ => &self.authority.scope,
        };
        let by_name = |person: &MlDsa65Did| {
            let name = person.to_string();
            vec![Atom::User(name.clone()), Atom::DisplayableToUser(name)]
        };
        Some(scope.reads.as_ref()?.iter().map(by_name).collect())
    }

    /// The person of this session's grant, with the limit of the grant (IDENT-24).
    pub(crate) fn reading_as(
        &self,
        person: PrincipalId,
        space: [u8; 32],
        members: &SpaceRoles,
    ) -> Granted {
        let scope = self.read.as_ref().map(|(_, read)| &read.scope);
        // A grant for a Home alone confers no membership in the space
        // that consumes its wishes.
        let here = self.reader(&space) == Some(person);
        let facts = Self::reader_facts(person, space, here.then_some(members));
        let limit = if here {
            scope.map_or(Some(vec![]), |scope| Self::named(scope, space, members))
        } else {
            self.limit_as(person)
        };
        Granted { facts, limit }
    }

    fn reader_facts(
        person: PrincipalId,
        space: [u8; 32],
        members: Option<&SpaceRoles>,
    ) -> Vec<Atom> {
        let name = crate::auth::did(&person.0);
        let member = reader_fact(space, &name, members.and_then(|roles| role(person, roles)));
        let person = [Atom::User(name.clone()), Atom::DisplayableToUser(name)];
        person.into_iter().chain(member).collect()
    }

    fn named(scope: &Scope, space: [u8; 32], members: &SpaceRoles) -> Option<ReadLimit> {
        let facts = |person: &MlDsa65Did| {
            Self::reader_facts(PrincipalId(person.digest()), space, Some(members))
        };
        Some(scope.reads.as_ref()?.iter().map(facts).collect())
    }

    pub(crate) fn admits_label(&self, label: &Label) -> bool {
        Self::within(&self.authority.scope, label)
    }

    fn within(scope: &Scope, label: &Label) -> bool {
        scope.reads.as_ref().is_none_or(|bound| {
            let ceiling = Self::ceiling(bound);
            is_more_restrictive_cnf(&label.confidentiality, &ceiling)
        })
    }

    /// RULING-PENDING(IDENT-15) Call at admission
    /// and again in batch order before commit. Store provenance only on success.
    pub fn event(
        &self,
        time: u64,
        space: &SpaceId,
        members: &SpaceRoles,
        event: &Event<'_>,
    ) -> Result<Option<Provenance>, ReasonClass> {
        self.live(time).map_err(|_| ReasonClass::ENDED)?;
        // RULING-PENDING(IDENT-15)
        // Gesture evidence binds the instrument that opened this session.
        if let Some(gesture) = &event.evidence {
            let signer = self
                .links
                .last()
                .map_or(self.principal(), |link| &link.delegate);
            let verified = gesture.key.try_into().is_ok_and(|key| {
                verify_cose(key, gesture.payload, gesture.signature).is_ok_and(|key| key == *signer)
            });
            if self.authority.acts_for || !verified {
                return Err(ReasonClass::Evidence);
            }
        } else if event.reviewed {
            return Err(ReasonClass::Evidence);
        }
        let access = self.role(space, members).ok_or(ReasonClass::NotFound)?;
        let required = event.requires;
        let person = role(self.access_principal(), members);
        if person.is_none_or(|role| role < required) {
            return Err(ReasonClass::missing_role(person, required));
        }
        if access < required
            || !self
                .authority
                .scope
                .verbs
                .contains(&(event.lineage, event.export.to_owned()))
        {
            return Err(ReasonClass::SCOPE);
        }
        Ok(self.provenance())
    }

    pub(crate) fn provenance(&self) -> Option<Provenance> {
        self.authority.acts_for.then(|| Provenance {
            issuer: self.access_principal(),
            delegations: match self.limits() {
                Some(limits) => limits.stored.links.iter().map(|l| l.id).collect(),
                None => vec![],
            },
        })
    }
}

impl super::Lease {
    /// Captures only facts already authenticated by the lease registry.
    pub(crate) fn verified(&self) -> Option<Verified> {
        self.with_live(|session, _| session.verified.clone())
            .ok()
            .map(Arc::unwrap_or_clone)
    }
}

#[test]
fn a_read_grant_keeps_the_places_of_new_rows_private() {
    use commonfabric_core_exec::client::Told;
    use commonfabric_core_identity::{ReadsFor, SigningKey};

    let signer = SigningKey::from_seed(&[1; 32]);
    let principal = PrincipalId(signer.did().digest());
    let mut session = direct(principal, None, 1, [0; 32]).unwrap();
    assert_eq!(session.told(), Told::Nothing);
    session.tab_list_changes = true;
    assert_eq!(session.told(), Told::Places);

    let grant = ReadDelegation::issue(
        &SigningKey::from_seed(&[2; 32]),
        signer.did().clone(),
        Some(SigningKey::from_seed(&[3; 32]).did().clone()),
        ReadsFor,
        Scope {
            spaces: Covered::All,
            role: Ceiling::Reader,
            further: false,
            verbs: Covered::Only(vec![]),
            reads: None,
        },
        0,
        Some(100),
    )
    .unwrap();
    let access = session
        .authority
        .verify_reads_for(&grant, 1, |_| false)
        .unwrap();
    session.read = Some((grant, access));
    assert!(session.unrestricted());
    assert_eq!(session.told(), Told::Rows);
}
