//! Deployment-wide negotiation and mutually authenticated connection leases.

use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use commonfabric_core_abi::session::{ClientKind, Closing, Control, Limits, Nonce, Open, Refused};
use commonfabric_core_exec::roles::role;
use commonfabric_core_identity::{SigningKey, verify_principal_signature};
use commonfabric_core_store::events::{AdmissionConfig, PrincipalId};
use commonfabric_core_verify::BOOTSTRAP_EXECUTION_PROFILE;
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::{
    HostResult,
    auth::{Auth, hex, parse_did},
    protocol::MAX_FRAME_BYTES,
};

/// A deployment can change its feature requirements while clients are connected.
#[derive(Clone, Debug)]
pub struct Features {
    pub offers: Vec<String>,
    pub requires: Vec<String>,
}

impl Default for Features {
    fn default() -> Self {
        Self {
            offers: vec!["base".into()],
            requires: vec!["base".into()],
        }
    }
}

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
    pub authority: Option<String>,
    pub lifetime_ms: u64,
    pub valid_for_ms: u64,
    pub features: Features,
    pub builds: Vec<Build>,
    pub server_build: String,
    pub events_per_second: u32,
}

impl Default for SessionConfig {
    fn default() -> Self {
        Self {
            authority: None,
            lifetime_ms: 3_600_000,
            valid_for_ms: 60_000,
            features: Features::default(),
            builds: vec![],
            server_build: env!("CARGO_PKG_VERSION").into(),
            events_per_second: crate::queue::Limits::default()
                .events_per_principal_instance_per_second as u32,
        }
    }
}

fn missing(required: &[String], offered: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|f| !offered.contains(f))
        .cloned()
        .collect()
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
        let unsupported = missing(&self.requires, &features.offers);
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
    principal: PrincipalId,
    expires: u64,
    requirements: Requirements,
    end: watch::Sender<Option<Closing>>,
    _client: Option<commonfabric_core_abi::session::ClientInfo>,
}

struct Registry {
    features: Features,
    sessions: BTreeMap<[u8; 32], Active>,
}

/// Operator handle for live policy changes and session accounting.
#[derive(Clone)]
pub struct Sessions(Arc<Mutex<Registry>>);

impl Sessions {
    /// Revokes incompatible tokens before notifying their socket writers.
    pub fn set_features(&self, features: Features) {
        let mut registry = self.0.lock().expect("sessions");
        registry.sessions.retain(|_, s| {
            if s.requirements.check(&features).is_err() {
                s.end.send_replace(Some(Closing::Features));
                return false;
            }
            true
        });
        registry.features = features;
    }

    pub fn active(&self) -> usize {
        self.0.lock().expect("sessions").sessions.len()
    }

    pub(crate) fn principal(&self, token: &[u8; 32]) -> Option<PrincipalId> {
        let registry = self.0.lock().ok()?;
        let session = registry.sessions.get(token)?;
        (now() < session.expires).then_some(session.principal)
    }
}

pub(crate) struct Deployment {
    key: SigningKey,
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

/// The nonce and peer DID have fixed widths. The authority occupies the tail.
pub fn open_bytes(nonce: &Nonce, identity: &str, authority: &str) -> Vec<u8> {
    [
        b"cf-row/open\0".as_slice(),
        nonce,
        identity.as_bytes(),
        authority.as_bytes(),
    ]
    .concat()
}

pub fn welcome_bytes(nonce: &Nonce, principal: &str) -> Vec<u8> {
    [b"cf-row/welcome\0".as_slice(), nonce, principal.as_bytes()].concat()
}

pub fn renew_bytes(nonce: &Nonce) -> Vec<u8> {
    [b"cf-row/renew\0".as_slice(), nonce].concat()
}

/// Signs compact JSON in lexicographic key order, with the authority delimited
/// separately from the description. The signature field is added afterward.
pub fn description_bytes(authority: &str, body: &Value) -> Vec<u8> {
    [
        b"cf-row/description\0".as_slice(),
        authority.as_bytes(),
        b"\0",
        body.to_string().as_bytes(),
    ]
    .concat()
}

impl Deployment {
    pub fn new(key: SigningKey, config: SessionConfig) -> HostResult<Self> {
        if config.lifetime_ms == 0
            || config.lifetime_ms > u32::MAX as u64
            || config.valid_for_ms == 0
        {
            return Err("Invalid session durations".into());
        }
        let sessions = Sessions(Arc::new(Mutex::new(Registry {
            features: config.features.clone(),
            sessions: BTreeMap::new(),
        })));
        Ok(Self {
            key,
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
            "compiler":{"version":env!("CARGO_PKG_VERSION"),"languages":[1]},
            "builds":self.config.builds,"serverBuild":self.config.server_build,
            "validFor":self.config.valid_for_ms,
        });
        let proof = self
            .key
            .try_sign(&description_bytes(authority, &body))
            .ok()?;
        body["signature"] = json!(hex(&proof));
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

    pub fn open(
        &self,
        auth: &Auth,
        nonce: &Nonce,
        authority: &str,
        m: Open,
    ) -> Result<(Lease, Control), Box<Control>> {
        let invalid = || Box::new(refuse(Refused::Authentication, vec![]));
        let key = parse_did(&m.signing_key).ok_or_else(invalid)?;
        let principal = PrincipalId(key.digest());
        // Only direct authority can be established without a delegation verifier.
        if !m.chain.is_empty() || m.scope.is_some() || role(principal, auth.signers()).is_none() {
            return Err(invalid());
        }
        verify_principal_signature(
            key.as_str(),
            &open_bytes(nonce, self.key.did().as_str(), authority),
            &m.signature,
        )
        .map_err(|_| invalid())?;
        let requirements = Requirements {
            understands: m.understands,
            requires: m.requires,
        };
        requirements.check(&self.features())?;
        if let ClientKind::Engine(core) = &m.kind
            && (!core.formats.contains(&1)
                || !core.profiles.contains(&BOOTSTRAP_EXECUTION_PROFILE.0))
        {
            return Err(Box::new(refuse(Refused::UpdateRequired, vec![])));
        }
        let proof = self
            .key
            .try_sign(&welcome_bytes(&m.client_nonce, key.as_str()))
            .map_err(|_| refuse(Refused::Unavailable, vec![]))?;
        let public_id = random()?;
        let token = random()?;
        let renewal_nonce = random()?;
        let (end, ended) = watch::channel(None);
        let mut registry = self.sessions.0.lock().expect("sessions");
        requirements.check(&registry.features)?;
        let expires = now() + self.config.lifetime_ms;
        registry.sessions.insert(
            token,
            Active {
                principal,
                expires,
                requirements,
                end,
                _client: m.client,
            },
        );
        let welcome = Control::Welcome {
            principal: m.signing_key.clone(),
            expires,
            renewal_nonce,
            retry_window_ms: AdmissionConfig::default().retry_window_ms,
            limits: Limits {
                message: MAX_FRAME_BYTES as u32,
                window: 65536,
                events_per_second: self.config.events_per_second,
            },
            token,
            server_signature: proof.to_vec(),
        };
        Ok((
            Lease {
                sessions: self.sessions.clone(),
                principal,
                public_id,
                engine: matches!(m.kind, ClientKind::Engine(_)),
                signing_key: m.signing_key,
                renewal_nonce,
                expires,
                token,
                ended,
            },
            welcome,
        ))
    }
}

pub(crate) struct Lease {
    sessions: Sessions,
    pub principal: PrincipalId,
    pub public_id: [u8; 32],
    pub engine: bool,
    signing_key: String,
    renewal_nonce: Nonce,
    expires: u64,
    pub token: [u8; 32],
    pub ended: watch::Receiver<Option<Closing>>,
}

impl Lease {
    pub fn remaining(&self) -> Duration {
        Duration::from_millis(self.expires.saturating_sub(now()))
    }

    pub fn live(&self) -> Result<(), Closing> {
        if let Some(reason) = *self.ended.borrow() {
            return Err(reason);
        }
        if now() >= self.expires {
            return Err(Closing::Expired);
        }
        Ok(())
    }

    pub fn renew(&mut self, signature: &[u8], lifetime: u64) -> Result<Control, Closing> {
        verify_principal_signature(
            &self.signing_key,
            &renew_bytes(&self.renewal_nonce),
            signature,
        )
        .map_err(|_| Closing::Authority)?;
        let nonce = random().map_err(|_| Closing::Restart)?;
        let mut registry = self.sessions.0.lock().expect("sessions");
        let session = registry
            .sessions
            .get_mut(&self.token)
            .ok_or(Closing::Features)?;
        let time = now();
        if time >= self.expires {
            return Err(Closing::Expired);
        }
        self.renewal_nonce = nonce;
        self.expires = time + lifetime;
        session.expires = self.expires;
        Ok(Control::Renewed {
            expires: self.expires,
            renewal_nonce: nonce,
        })
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        self.sessions
            .0
            .lock()
            .expect("sessions")
            .sessions
            .remove(&self.token);
    }
}
