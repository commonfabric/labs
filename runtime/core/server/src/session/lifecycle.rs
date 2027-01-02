//! Deployment-wide negotiation and mutually authenticated connection leases.

#[path = "burst.rs"]
pub mod burst;
#[path = "chain.rs"]
pub mod chain;
#[path = "interaction.rs"]
pub(crate) mod interaction;
#[path = "../exec_core/live_root.rs"]
pub mod live_root;
#[path = "statement.rs"]
pub(crate) mod statement;
#[cfg(test)]
#[path = "lifecycle_tests.rs"]
mod tests;

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::session::{
    COMPACT_VIEWS, COMPUTED_FILES, COMPUTED_LINKS, COMPUTED_VIEWS, ClientKind, Closing, Control,
    FIRST_DRAWING, LOOKED_UP_VALUES, Limits, Nonce, Open, PARTS, RELEASE_SESSION, Refused,
    TAB_LIST_CHANGES, UNANSWERED_EVENTS,
};

use commonfabric_core_identity::{PublicKey, Revocation, SigningKey, verify_cose};
use commonfabric_core_protocol::presence::{FEATURE, PresenceLimits};
use commonfabric_core_store::events::{AdmissionConfig, PrincipalId};
use commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::{HostResult, auth::hex, protocol::MAX_FRAME_BYTES};

pub use commonfabric_core_protocol::lifecycle::*;

#[derive(Clone, Debug, Serialize)]
pub struct Build {
    pub identifier: String,
    pub formats: Vec<u32>,
    pub profiles: Vec<String>,
    pub manifest: String,
}

/// Durations are in milliseconds. A reverse proxy supplies the configured
/// public authority unchanged in Host.
pub struct SessionConfig {
    pub limits: crate::queue::Limits,
    pub presence: Option<PresenceLimits>,
    /// Delegated sessions require explicit caps and a home-space provider.
    pub delegations: Option<chain::Policy>,
    pub authority: Option<String>,
    pub max_sessions: u32,
    pub lifetime_ms: u64,
    pub valid_for_ms: u64,
    pub features: Features,
    pub builds: Vec<Build>,
    pub server_build: String,
    pub events_per_second: u32,

    /// How long a press can name a replaced delivery (CLIENT-68) and how
    /// long a person has to confirm a space act (SPACE-25).
    pub render_validity_ms: u64,

    /// Allow large signed test frames to finish verification in debug builds.
    #[cfg(feature = "measure")]
    pub seal_deadline_ms: u32,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            presence: None,
            authority: None,
            delegations: Some(chain::Policy::local()),
            max_sessions: 8,
            lifetime_ms: 3_600_000,
            valid_for_ms: 60_000,
            features: Features::default(),
            limits: Default::default(),
            builds: vec![],
            server_build: env!("CARGO_PKG_VERSION").into(),
            render_validity_ms: 60_000,
            #[cfg(feature = "measure")]
            seal_deadline_ms: 1000,
            events_per_second: crate::queue::Limits::default()
                .events_per_principal_instance_per_second as u32,
        }
    }
}

pub(crate) fn refuse(reason: Refused, features: Vec<String>) -> Control {
    Control::Refused {
        reason,
        features,
        retry_after_ms: (reason == Refused::Unavailable).then_some(1000),
    }
}

#[derive(Clone)]
struct Requirements {
    understands: Vec<String>,
    requires: Vec<String>,
}

impl Requirements {
    fn check(&self, features: &Features) -> Result<(), Box<Control>> {
        let mut unsupported = missing(&self.requires, &features.offers);
        unsupported.retain(|name| {
            !matches!(
                name.as_str(),
                "d52"
                    | "live-edits"
                    | "restore-gap"
                    | "mount-reuse"
                    | "mount-moves"
                    | "removed-rows"
                    | "failed-parts"
                    | "called-values"
                    | UNANSWERED_EVENTS
                    | COMPACT_VIEWS
                    | FIRST_DRAWING
                    | "list-reason"
                    | PARTS
                    | RELEASE_SESSION
                    | TAB_LIST_CHANGES
                    | COMPUTED_VIEWS
                    | COMPUTED_LINKS
                    | LOOKED_UP_VALUES
                    | COMPUTED_FILES
            )
        });
        if !unsupported.is_empty() {
            return Err(Box::new(refuse(Refused::Features, unsupported)));
        }
        let absent = missing(&features.requires, &self.understands);
        if !absent.is_empty() {
            return Err(Box::new(refuse(Refused::UpdateRequired, absent)));
        }
        Ok(())
    }
}

struct Active {
    verified: Arc<chain::Verified>,
    expires: u64,
    requirements: Requirements,
    end: watch::Sender<Option<Closing>>,
    _client: Option<commonfabric_core_abi::session::ClientInfo>,
    router_identity: Option<String>,
}

struct Registry {
    presence_configured: bool,
    features: Features,
    sessions: BTreeMap<[u8; 32], Active>,
}

/// Operator handle for live policy changes and session accounting.
#[derive(Clone)]
pub struct Sessions(
    Arc<Mutex<Registry>>,
    Option<crate::presence::dispatch::Relay>,
);

impl Sessions {
    /// A registry that holds only the server's own session for `principal`.
    /// The session has the rights of that person acting as themselves, belongs
    /// to no connection and has no end. Returns it with its token.
    pub(crate) fn detached(
        principal: PrincipalId,
    ) -> HostResult<(Self, chain::Verified, [u8; 32])> {
        Self::of_server(|redaction| {
            chain::direct(principal, None, now(), redaction)
                .map_err(|_| "Invalid principal of a detached session".into())
        })
    }

    /// As [`Self::detached`], with the limits that a session had.
    pub(crate) fn limited(
        limits: &std::sync::Arc<chain::SessionLimits>,
        policy: Option<&chain::Policy>,
    ) -> HostResult<(Self, chain::Verified, [u8; 32])> {
        Self::of_server(|redaction| chain::limited(limits, policy, redaction))
    }

    fn of_server(
        verified: impl FnOnce([u8; 32]) -> HostResult<chain::Verified>,
    ) -> HostResult<(Self, chain::Verified, [u8; 32])> {
        let random = || random().map_err(|_| "No randomness for a session");
        let token = random()?;
        let verified = verified(random()?)?;
        let session = Active {
            verified: Arc::new(verified.clone()),
            expires: u64::MAX,
            requirements: Requirements {
                understands: vec![],
                requires: vec![],
            },
            end: watch::channel(None).0,
            _client: None,
            router_identity: None,
        };
        let registry = Registry {
            presence_configured: false,
            features: Features {
                offers: vec![],
                requires: vec![],
            },
            sessions: BTreeMap::from([(token, session)]),
        };
        Ok((Self(Arc::new(Mutex::new(registry)), None), verified, token))
    }

    /// Bound only for a deployment configured with presence limits.
    pub fn relay(&self) -> Option<&crate::presence::dispatch::Relay> {
        self.1.as_ref()
    }

    /// Revokes incompatible tokens before notifying their socket writers.
    pub fn set_features(&self, features: Features) {
        let mut registry = self.0.lock().expect("sessions");
        if !registry.presence_configured && features.offers.iter().any(|f| f == FEATURE) {
            eprintln!("Presence requires configured bounds at startup");
            return;
        }
        registry.sessions.retain(|_, s| {
            if s.requirements.check(&features).is_err() {
                close(&s.end, Closing::Features);
                return false;
            }
            true
        });
        registry.features = features;
    }

    pub fn active(&self) -> usize {
        self.0.lock().expect("sessions").sessions.len()
    }

    /// The router certificate identities (leaf Subject CN or `sha256:`
    /// fingerprint) of currently active routed sessions.
    pub fn routed_identities(&self) -> Vec<String> {
        self.0
            .lock()
            .expect("sessions")
            .sessions
            .values()
            .filter_map(|s| s.router_identity.clone())
            .collect()
    }

    /// RULING-PENDING(IDENT-20) The home-space writer calls this after
    /// publishing records made outside the local session registry.
    pub fn refresh_authority(&self) {
        let sessions: Vec<_> = self
            .0
            .lock()
            .expect("sessions")
            .sessions
            .iter()
            .map(|(&token, s)| (token, s.verified.clone()))
            .collect();
        for (token, verified) in sessions {
            if verified.live(now()).is_err() {
                let mut registry = self.0.lock().expect("sessions");
                if let Some(s) = registry.sessions.remove(&token) {
                    close(&s.end, Closing::Authority);
                }
            }
        }
    }

    /// Ends the sessions that one of `revocations` revokes. This asks no
    /// provider, so a session whose issuer's records are unavailable stays
    /// open, and its next use is refused.
    pub(crate) fn end_revoked(&self, revocations: &[Revocation]) {
        let mut registry = self.0.lock().expect("sessions");
        registry.sessions.retain(|_, s| {
            let revoked = s.verified.revoked_by(revocations);
            if revoked {
                close(&s.end, Closing::Authority);
            }
            !revoked
        });
    }

    pub(crate) fn principal(&self, token: &[u8; 32]) -> Option<PrincipalId> {
        self.with_live(token, |s, _| PrincipalId(s.verified.principal().digest()))
            .ok()
    }

    /// Whether the session is registered, open and unexpired. This never asks
    /// the revocation provider, so a caller may hold a lock. It is no evidence
    /// of authority: check [`Self::principal`] before releasing anything.
    pub(crate) fn registered(&self, token: &[u8; 32]) -> bool {
        self.0.lock().is_ok_and(|registry| {
            registry
                .sessions
                .get(token)
                .is_some_and(|s| s.open(now()).is_ok())
        })
    }

    /// Applies `act` to a session whose authority holds at the current time.
    ///
    /// The provider can wait on the network, and a runtime worker that waits
    /// for the registry can be the one that would read the provider's reply.
    /// So the check runs without the registry, and the session must still be
    /// registered and open afterwards.
    fn with_live<T>(
        &self,
        token: &[u8; 32],
        act: impl FnOnce(&mut Active, u64) -> T,
    ) -> Result<T, Closing> {
        let (verified, end) = {
            let registry = self.0.lock().map_err(|_| Closing::Restart)?;
            let session = registry.sessions.get(token).ok_or(Closing::Authority)?;
            if let Some(reason) = *session.end.borrow() {
                return Err(reason);
            }
            (session.verified.clone(), session.end.clone())
        };
        if let Err(reason) = verified.live(now()) {
            close(&end, reason);
            return Err(reason);
        }
        let mut registry = self.0.lock().map_err(|_| Closing::Restart)?;
        let session = registry.sessions.get_mut(token).ok_or(Closing::Authority)?;
        let time = now();
        session.open(time)?;
        Ok(act(session, time))
    }
}

impl Active {
    fn open(&self, time: u64) -> Result<(), Closing> {
        if let Some(reason) = *self.end.borrow() {
            return Err(reason);
        }
        if time >= self.expires {
            return Err(Closing::Expired);
        }
        Ok(())
    }
}

/// Ends a session. The first reason stands.
fn close(end: &watch::Sender<Option<Closing>>, reason: Closing) {
    end.send_if_modified(|current| {
        let first = current.is_none();
        current.get_or_insert(reason);
        first
    });
}

pub(crate) struct Deployment {
    pub(crate) system_patterns: bool,
    pub(crate) key: Arc<SigningKey>,
    pub config: SessionConfig,
    pub sessions: Sessions,
}

pub(crate) fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("system clock")
        .as_millis() as u64
}

fn random<const N: usize>() -> Result<[u8; N], Box<Control>> {
    let mut bytes = [0; N];
    getrandom::fill(&mut bytes).map_err(|_| refuse(Refused::Unavailable, vec![]))?;
    Ok(bytes)
}

impl Deployment {
    pub fn new(key: SigningKey, config: SessionConfig) -> HostResult<Self> {
        if config.presence.is_some_and(|p| !p.valid())
            || (config.features.offers.iter().any(|f| f == FEATURE) && config.presence.is_none())
        {
            return Err("Invalid presence limits".into());
        }
        if config.max_sessions == 0
            || config.lifetime_ms == 0
            || config.lifetime_ms > u32::MAX as u64
            || config.valid_for_ms == 0
        {
            return Err("Invalid session durations".into());
        }
        let sessions = Sessions(
            Arc::new(Mutex::new(Registry {
                presence_configured: config.presence.is_some(),
                features: config.features.clone(),
                sessions: BTreeMap::new(),
            })),
            config
                .presence
                .and_then(crate::presence::dispatch::Relay::new),
        );
        Ok(Self {
            key: Arc::new(key),
            system_patterns: false,
            config,
            sessions,
        })
    }

    fn features(&self) -> Features {
        self.sessions.0.lock().expect("sessions").features.clone()
    }

    pub fn description(&self, authority: &str) -> Option<Value> {
        #[derive(Serialize)]
        struct Plans {
            formats: [u32; 1],
            profiles: [String; 1],
        }
        let plans = Plans {
            formats: [1],
            profiles: [hex(&BOOTSTRAP_EXECUTION_PROFILE.0)],
        };
        let policy = self.features();
        let mut body = json!({
            "identity":self.key.did().as_str(),"socket":"/ws",
            "offers":policy.offers,"requires":policy.requires,
            "plans":plans,
            "compiler":{"version":commonfabric_core_compiler::VERSION.to_string(),"languages":[1]},
            "builds":self.config.builds,"serverBuild":self.config.server_build,
            "validFor":self.config.valid_for_ms,
        });
        if self.system_patterns {
            use crate::directory::system::{HOME_ROOT, PROFILE_ROOT, PROPOSALS};
            body["system_patterns"] = json!({
                "publisher":self.key.did().as_str(),
                "space":self.key.did().as_str(),
                "default_roots":crate::directory::system::defaults::description(self.key.did().as_str()),
                "home_root":HOME_ROOT.compiled.updated_lock.lineage,
                "profile_root":PROFILE_ROOT.compiled.updated_lock.lineage,
                "proposals":PROPOSALS.compiled.updated_lock.lineage,
            });
        }
        sign_description(&self.key, authority, &mut body).ok()?;
        Some(body)
    }

    pub fn challenge(&self, nonce: Nonce) -> Control {
        let features = self.features();
        Control::Challenge {
            nonce,
            identity: self.key.did().to_string(),
            time: now(),
            offers: features.offers,
            requires: features.requires,
        }
    }

    #[cfg(test)]
    pub fn open(
        &self,
        nonce: &Nonce,
        authority: &str,
        m: Open,
        reads_for: Option<&[u8]>,
        keys: &mut chain::Keys,
    ) -> Result<(Lease, Control), Box<Control>> {
        self.open_with_home(nonce, authority, m, reads_for, None, keys)
    }

    /// A device can supply the issuer's signed personal genesis at enrollment.
    pub(crate) fn open_with_home(
        &self,
        nonce: &Nonce,
        authority: &str,
        m: Open,
        reads_for: Option<&[u8]>,
        home: Option<&commonfabric_core_abi::space::Genesis>,
        keys: &mut chain::Keys,
    ) -> Result<(Lease, Control), Box<Control>> {
        let invalid = || Box::new(refuse(Refused::Authentication, vec![]));
        let verified = chain::verify_session(
            &m,
            reads_for,
            home,
            keys,
            &open_bytes(nonce, self.key.did().as_str(), authority),
            Some(self.key.did()),
            self.config.delegations.as_ref(),
            now(),
            *self.key.redaction_key(),
        )
        .map_err(|reason| refuse(reason, vec![]))?;
        let verified = Arc::new(verified);
        let signing_key = verified.public_key.clone();
        let interaction = commonfabric_core_protocol::interaction::Session {
            session_slot: 0,
            session_anchor: commonfabric_core_identity::session_anchor(
                self.key.did().as_str(),
                nonce,
                &m.client_nonce,
                verified.public_key.as_deref().ok_or_else(invalid)?,
            ),
            welcome: Some(commonfabric_core_protocol::interaction::Limits {
                micro_mac_key: random()?,
                seal_age_ms: 500,
                max_unsealed_frames: 32,
                max_unsealed_bytes: 65536,
                #[cfg(not(feature = "measure"))]
                seal_deadline_ms: 1000,
                #[cfg(feature = "measure")]
                seal_deadline_ms: self.config.seal_deadline_ms,
                render_validity_ms: self.config.render_validity_ms,
            }),
        };
        let principal = verified.principal().digest();
        let acting = verified.principal().to_string();

        let supports = |name: &str| m.understands.iter().chain(&m.requires).any(|f| f == name);
        let signed = supports(D52_COMPACT);
        if supports("d52") && !signed {
            return Err(Box::new(refuse(
                Refused::UpdateRequired,
                vec![D52_COMPACT.into()],
            )));
        }
        let live_edits = supports("live-edits");
        let restore_gap = supports("restore-gap");
        let mount_reuse = supports("mount-reuse");
        let mount_moves = mount_reuse && supports("mount-moves");
        let removed_rows = supports("removed-rows");
        let compact_views = supports(COMPACT_VIEWS);
        let failed_parts = supports("failed-parts");
        let called_values = supports("called-values");
        let unanswered_events = called_values && supports(UNANSWERED_EVENTS);
        let first_drawing = supports(FIRST_DRAWING);
        let list_reason = supports("list-reason");
        let release_session = supports(RELEASE_SESSION);
        let parts = supports(PARTS);
        let tab_list_changes = supports(TAB_LIST_CHANGES);
        let computed_views = supports(COMPUTED_VIEWS);
        let computed_links = supports(COMPUTED_LINKS);
        let looked_up_values = supports(LOOKED_UP_VALUES);
        let computed_files = supports(COMPUTED_FILES);
        let mut requirements = Requirements {
            understands: m.understands,
            requires: m.requires,
        };
        // Selecting signed interactions makes compact evidence mandatory for the lease.
        if signed && !requirements.requires.iter().any(|f| f == D52_COMPACT) {
            requirements.requires.push(D52_COMPACT.into());
        }
        requirements.check(&self.features())?;
        if let ClientKind::Engine(core) = &m.kind
            && (!core.formats.contains(&1)
                || !core.profiles.contains(&BOOTSTRAP_EXECUTION_PROFILE.0))
        {
            return Err(Box::new(refuse(Refused::UpdateRequired, vec![])));
        }
        let signature = self
            .key
            .try_sign1(&welcome_bytes(&m.client_nonce, &acting))
            .map_err(|_| refuse(Refused::Unavailable, vec![]))?;
        let public_id = random()?;
        let token = random()?;
        let renewal_nonce = random()?;
        let (end, ended) = watch::channel(None);
        let mut registry = self.sessions.0.lock().expect("sessions");
        requirements.check(&registry.features)?;
        let configured = now() + self.config.lifetime_ms;
        let deadline = verified.expires();
        let expires = configured.min(deadline.unwrap_or(u64::MAX));
        // RULING-PENDING(IDENT-20) Even an idle subscription must close
        // with authority when the last link expires. Renewal cannot move it.
        if let Some(at) = deadline {
            let notify = end.clone();
            tokio::spawn(async move {
                tokio::select! {
                    _ = notify.closed() => {},
                    _ = tokio::time::sleep(Duration::from_millis(at.saturating_sub(now()))) => {
                        close(&notify, Closing::Authority);
                    }
                }
            });
        }
        let presence = self.config.presence.filter(|_| {
            requirements.understands.iter().any(|f| f == FEATURE)
                && registry.features.offers.iter().any(|f| f == FEATURE)
        });
        registry.sessions.insert(
            token,
            Active {
                verified: verified.clone(),
                expires,
                requirements,
                end,
                _client: m.client,
                router_identity: None,
            },
        );
        let event_bytes = match m.kind {
            ClientKind::Engine(_) => self.config.limits.batch_bytes(),
            ClientKind::Row => commonfabric_core_store::sequencer::BatchLimits::default().max_bytes,
        };
        let welcome = Control::Welcome {
            // The socket adds negotiated transport features after authentication.
            offers: registry
                .features
                .offers
                .iter()
                .filter(|f| *f != FEATURE && *f != RELEASE_SESSION && *f != TAB_LIST_CHANGES)
                .cloned()
                .collect(),
            principal: acting,
            expires,
            renewal_nonce,
            retry_window_ms: AdmissionConfig::default().retry_window_ms,
            limits: Limits {
                message: MAX_FRAME_BYTES as u32,
                max_event_bytes: Some(event_bytes.min(MAX_FRAME_BYTES) as u32),
                max_value_bytes: Some(commonfabric_core_protocol::MAX_STRING_UNITS as u32),
                window: 65536,
                events_per_second: self.config.events_per_second,
            },
            token,
            server_key: keys.first_welcome().then(|| self.key.public_key().to_vec()),
            server_signature: signature.to_vec(),
        };
        drop(registry);
        if presence.is_some()
            && let Some(relay) = self.sessions.relay()
        {
            relay.connect(public_id, principal);
        }
        let lease = Lease {
            signed,
            routed: false,
            router_identity: None,
            live_edits,
            restore_gap,
            mount_reuse,
            mount_moves,
            removed_rows,
            compact_views,
            failed_parts,
            called_values,
            unanswered_events,
            first_drawing,
            list_reason,
            tab_list_changes,
            computed_views,
            computed_links,
            looked_up_values,
            computed_files,
            release_session,
            held_plans: Default::default(),
            parts,
            interaction,
            presence,
            authority: authority.to_owned(),
            sessions: self.sessions.clone(),
            public_id,
            engine: matches!(m.kind, ClientKind::Engine(_)),
            signing_key,
            renewal_nonce,
            configured,
            deadline,
            token,
            ended,
        };
        // A refresh evicts only the sessions it finds. Check once this one is
        // registered, so that a concurrent revocation reaches it either way.
        verified
            .check_live(now())
            .map_err(|reason| refuse(reason, vec![]))?;
        Ok((lease, welcome))
    }
}

impl Deployment {
    /// Leases one interconnect stream's session at `authority`: either
    /// `principal` acting as itself ([`chain::direct`]) when `delegation` is
    /// `None`, or a verified delegated/scoped session
    /// ([`chain::verify_delegated`]) when `delegation` is `Some`. The router
    /// renews its client's session and the session ends with the stream, so
    /// the lease has no expiry of its own beyond any delegation expiry; it
    /// ends when dropped, when a delegation expires, or when the operator
    /// revokes it as any other.
    ///
    /// `server` is the identity that the router's `challenge` named, which the
    /// client signed: a delegation has to name it (IDENT-30). A proof that
    /// names no server admits no delegation.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn admit_routed(
        &self,
        principal: PrincipalId,
        binding: Option<&crate::interconnect::SessionBinding>,
        binding_proof_verified: bool,
        delegation: Option<&crate::interconnect::SessionDelegation>,
        client_kind: &ClientKind,
        authority: &str,
        router_identity: Option<String>,
        server: Option<&commonfabric_core_identity::MlDsa65Did>,
        require_binding: bool,
    ) -> Result<Lease, Closing> {
        if (require_binding || delegation.is_some())
            && (binding.is_none() || !binding_proof_verified)
        {
            return Err(Closing::Authority);
        }
        if let ClientKind::Engine(core) = client_kind
            && (!core.formats.contains(&1)
                || !core.profiles.contains(&BOOTSTRAP_EXECUTION_PROFILE.0))
        {
            return Err(Closing::Features);
        }
        let time = now();
        let verified = match delegation {
            Some(del) => {
                let b = binding.ok_or(Closing::Authority)?;
                let signer = commonfabric_core_identity::did_from_public_key(&b.public_key);
                let verified = chain::verify_delegated(
                    signer,
                    *b.public_key,
                    &del.chain,
                    del.scope.as_deref(),
                    del.reads_for.as_deref(),
                    None,
                    None,
                    server,
                    self.config.delegations.as_ref(),
                    time,
                    *self.key.redaction_key(),
                )
                .map_err(|_| Closing::Authority)?;
                // The verified acting principal (the exact principal
                // `Control::Welcome` gave the client) must match the header.
                if PrincipalId(verified.principal().digest()) != principal {
                    return Err(Closing::Authority);
                }
                verified
            }
            None => {
                let mut verified = chain::direct(
                    principal,
                    self.config.delegations.as_ref(),
                    time,
                    *self.key.redaction_key(),
                )
                .map_err(|_| Closing::Authority)?;
                // A signed direct session's binding names the key that signed
                // the client's `open`: what the client signs verifies against it.
                if let Some(b) = binding {
                    if commonfabric_core_identity::did_from_public_key(&b.public_key).digest()
                        != principal.0
                    {
                        return Err(Closing::Authority);
                    }
                    verified.public_key = Some(Arc::new(*b.public_key));
                }
                verified
            }
        };
        let verified = Arc::new(verified);
        let signing_key = verified.public_key.clone();
        let unavailable = |_: Box<Control>| Closing::Restart;
        let public_id = random().map_err(unavailable)?;
        let token = random().map_err(unavailable)?;
        let renewal_nonce = random().map_err(unavailable)?;
        let micro_mac_key = if binding.is_some() {
            Some(random().map_err(unavailable)?)
        } else {
            None
        };
        let (end, ended) = watch::channel(None);
        let deadline = verified.expires();
        let expires = deadline.unwrap_or(u64::MAX);
        if let Some(at) = deadline
            && let Ok(handle) = tokio::runtime::Handle::try_current()
        {
            let notify = end.clone();
            handle.spawn(async move {
                tokio::select! {
                    _ = notify.closed() => {},
                    _ = tokio::time::sleep(Duration::from_millis(at.saturating_sub(now()))) => {
                        close(&notify, Closing::Authority);
                    }
                }
            });
        }
        let mut registry = self.sessions.0.lock().expect("sessions");
        // The router negotiated features with the client, so the session
        // understands exactly what the deployment requires. A signed routed
        // session also requires compact evidence, matching `open_with_home`.
        let mut requirements = Requirements {
            understands: registry.features.requires.clone(),
            requires: vec![],
        };
        if binding.is_some() {
            requirements.requires.push(D52_COMPACT.into());
        }
        requirements
            .check(&registry.features)
            .map_err(|_| Closing::Authority)?;
        registry.sessions.insert(
            token,
            Active {
                verified: verified.clone(),
                expires,
                requirements,
                end,
                _client: None,
                router_identity: router_identity.clone(),
            },
        );
        drop(registry);
        let interaction = match (binding, micro_mac_key) {
            // The router verified the client's `open` and welcomed it
            // signed: the session is bound as the router bound it. Live
            // edits are not negotiated through a router, so the MAC key
            // is the host's own and authenticates nothing.
            (Some(b), Some(micro_mac_key)) => commonfabric_core_protocol::interaction::Session {
                session_slot: b.slot,
                session_anchor: b.anchor,
                welcome: Some(commonfabric_core_protocol::interaction::Limits {
                    micro_mac_key,
                    seal_age_ms: 500,
                    max_unsealed_frames: 32,
                    max_unsealed_bytes: 65536,
                    #[cfg(not(feature = "measure"))]
                    seal_deadline_ms: 1000,
                    #[cfg(feature = "measure")]
                    seal_deadline_ms: self.config.seal_deadline_ms,
                    render_validity_ms: b.render_validity_ms,
                }),
            },
            // An unsigned session binds nothing, so nothing it signs
            // verifies.
            _ => commonfabric_core_protocol::interaction::Session {
                session_slot: 0,
                session_anchor: [0; 32],
                welcome: None,
            },
        };
        let lease = Lease {
            signed: binding.is_some(),
            routed: true,
            router_identity,
            live_edits: false,
            restore_gap: false,
            mount_reuse: false,
            mount_moves: false,
            removed_rows: false,
            compact_views: false,
            failed_parts: false,
            called_values: false,
            unanswered_events: false,
            first_drawing: false,
            list_reason: false,
            tab_list_changes: false,
            computed_views: false,
            computed_links: false,
            looked_up_values: false,
            computed_files: false,
            release_session: false,
            held_plans: Default::default(),
            parts: false,
            interaction,
            presence: None,
            authority: authority.to_owned(),
            sessions: self.sessions.clone(),
            public_id,
            engine: matches!(client_kind, ClientKind::Engine(_)),
            signing_key,
            renewal_nonce,
            configured: u64::MAX,
            deadline,
            token,
            ended,
        };
        // As in `open_with_home`, check once the session is registered.
        verified.live(now())?;
        Ok(lease)
    }
}

pub(crate) struct Lease {
    pub signed: bool,
    pub routed: bool,
    pub router_identity: Option<String>,
    pub live_edits: bool,
    pub restore_gap: bool,
    pub mount_reuse: bool,
    pub mount_moves: bool,
    pub removed_rows: bool,
    pub compact_views: bool,
    pub failed_parts: bool,
    pub called_values: bool,
    /// An event can name earlier ones that the page has no answer to.
    pub unanswered_events: bool,
    pub first_drawing: bool,
    /// The page can show why a list has no rows.
    pub list_reason: bool,
    pub tab_list_changes: bool,
    pub computed_views: bool,
    pub computed_links: bool,
    pub looked_up_values: bool,
    pub computed_files: bool,
    pub release_session: bool,
    /// The plans whose bytes the socket leaves out of each `first`.
    pub held_plans: crate::http::socket::HeldPlans,
    pub parts: bool,
    pub interaction: commonfabric_core_protocol::interaction::Session,
    pub presence: Option<PresenceLimits>,
    pub authority: String,
    sessions: Sessions,

    pub public_id: [u8; 32],
    pub engine: bool,
    /// The key `open` authenticated, which signs each renewal. A routed
    /// session that the router did not bind to a key has none, and cannot
    /// renew here.
    signing_key: Option<Arc<PublicKey>>,
    renewal_nonce: Nonce,
    configured: u64,
    deadline: Option<u64>,
    pub token: [u8; 32],
    pub ended: watch::Receiver<Option<Closing>>,
}

impl Lease {
    pub fn remaining(&self) -> Duration {
        // The authority timer owns ties, including after renewal.
        if self.deadline.is_some_and(|at| at <= self.configured) {
            return Duration::MAX;
        }
        Duration::from_millis(self.configured.saturating_sub(now()))
    }

    pub fn live(&self) -> Result<(), Closing> {
        self.with_live(|_, _| ())
    }

    /// As [`Sessions::with_live`]. An ended session reports why it ended.
    fn with_live<T>(&self, act: impl FnOnce(&mut Active, u64) -> T) -> Result<T, Closing> {
        self.sessions
            .with_live(&self.token, act)
            .map_err(|reason| self.ended.borrow().unwrap_or(reason))
    }

    pub fn renew(&mut self, signature: &[u8], lifetime: u64) -> Result<Control, Closing> {
        let key = self.signing_key.as_deref().ok_or(Closing::Authority)?;
        verify_cose(key, &renew_bytes(&self.renewal_nonce), signature)
            .map_err(|_| Closing::Authority)?;
        let nonce = random().map_err(|_| Closing::Restart)?;
        let (configured, expires) = self.with_live(|session, time| {
            let configured = time + lifetime;
            session.expires = configured.min(session.verified.expires().unwrap_or(u64::MAX));
            (configured, session.expires)
        })?;
        self.renewal_nonce = nonce;
        self.configured = configured;
        Ok(Control::Renewed {
            expires,
            renewal_nonce: nonce,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        if self.presence.is_some()
            && let Some(relay) = self.sessions.relay()
        {
            relay.disconnect(self.public_id);
        }
        self.sessions
            .0
            .lock()
            .expect("sessions")
            .sessions
            .remove(&self.token);
    }
}
