//! A stored server description informs the native host while offline.
//! Every connection still discovers and verifies current deployment policy.

use super::*;
use crate::session::discovery_origin;
use commonfabric_core_identity::MlDsa65Did;
use commonfabric_core_protocol::lifecycle::verify_description;

pub(crate) struct Discovery {
    pub(crate) observed: u64,
    pub(crate) origin: String,
    pub(crate) body: Json,
}

/// Signed public deployment metadata. Only a live welcome grants features.
pub struct StoredDescription {
    pub body: Json,
    pub observed_ms: u64,
    pub expires_ms: u64,
}

fn deadline(body: &Json, observed: u64) -> Option<u64> {
    let lifetime = body["validFor"].as_u64()?;
    observed
        .checked_add(lifetime)
        .filter(|end| lifetime > 0 && *end <= i64::MAX as u64)
}

impl Discovery {
    pub(super) fn save(&self, store: &Mutex<Database>) -> Result<()> {
        let expires = deadline(&self.body, self.observed)
            .filter(|end| now() < *end)
            .unwrap_or(self.observed);
        let bytes = serde_json::to_vec(&(&self.origin, &self.body))?;
        store
            .lock()
            .map_err(|_| "Replica unavailable")?
            .try_save_description(self.observed, expires, bytes)
    }
}

impl Replica {
    pub(crate) fn remember_description(&self, discovery: Arc<Discovery>) {
        let mut pending = self.description.lock().unwrap();
        if let Some(current) = pending.as_ref() {
            if discovery.observed > current.observed {
                *pending = Some(discovery);
            }
        } else if self.writer.try_send(Work::Description).is_ok() {
            *pending = Some(discovery);
        }
    }

    /// Reads the last public description of this exact origin without a
    /// network request. A miss never substitutes a description from an alias.
    pub fn server_description(&self, endpoint: &str) -> Result<Option<StoredDescription>> {
        let (uri, _) = discovery_origin(endpoint)?;
        let host = uri
            .authority()
            .ok_or("Missing deployment authority")?
            .as_str();
        let scheme = uri.scheme_str().ok_or("Missing deployment scheme")?;
        let Some((observed_ms, expires_ms, bytes)) = self.database()?.load_description(now())?
        else {
            return Ok(None);
        };
        let Ok((origin, body)) = serde_json::from_slice::<(String, Json)>(&bytes) else {
            return Ok(None);
        };
        if origin != format!("{scheme}://{host}")
            || deadline(&body, observed_ms) != Some(expires_ms)
        {
            return Ok(None);
        }
        if verify_description(host, &mut body.clone()).is_err() {
            return Ok(None);
        }
        let deployment: MlDsa65Did = body["identity"]
            .as_str()
            .ok_or("Missing identity")?
            .parse()?;
        if deployment.digest() != self.deployment
            || self.is_invalid()
            || !(observed_ms..expires_ms).contains(&now())
        {
            return Ok(None);
        }
        Ok(Some(StoredDescription {
            body,
            observed_ms,
            expires_ms,
        }))
    }
}
