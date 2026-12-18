//! Negotiated session features and authenticated signing domains.
use crate::session::{Control, Nonce};
use serde_json::Value;
pub const PROTOCOL: &str = "cf-row-v1";
pub const D52_COMPACT: &str = "d52-compact";
pub const LOCK_EDITS: &str = "lock-edits";
pub const WRITE_BOUND: &str = "acts-for-write-bound";
/// A deployment can change its feature requirements while clients are connected.
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Features {
    pub offers: Vec<String>,
    pub requires: Vec<String>,
}

impl Features {
    pub fn validate(&self) -> Result<(), &'static str> {
        if !self.requires.iter().any(|name| name == "base")
            || !missing(&self.requires, &self.offers).is_empty()
            || self.offers.iter().any(|name| name.is_empty())
            || (Control::Challenge {
                nonce: [0; 16],
                identity: commonfabric_core_identity::MlDsa65Did::from_digest([0; 32]).to_string(),
                time: 0,
                offers: self.offers.clone(),
                requires: self.requires.clone(),
            })
            .encode()
            .is_none()
        {
            return Err("Invalid feature configuration");
        }
        Ok(())
    }
}

impl Default for Features {
    fn default() -> Self {
        Self {
            offers: vec![
                "base".into(),
                WRITE_BOUND.into(),
                LOCK_EDITS.into(),
                D52_COMPACT.into(),
            ],
            requires: vec!["base".into()],
        }
    }
}

pub fn missing(required: &[String], offered: &[String]) -> Vec<String> {
    required
        .iter()
        .filter(|f| !offered.contains(f))
        .cloned()
        .collect()
}

/// The nonce and peer DID have fixed widths. The authority occupies the tail.
pub fn open_bytes(nonce: &Nonce, identity: &str, authority: &str) -> Vec<u8> {
    [
        b"cf-row/open-v2\0".as_slice(),
        nonce,
        identity.as_bytes(),
        authority.as_bytes(),
    ]
    .concat()
}

/// Signs a description for `authority`, and adds the deployment's key and
/// the signature to it as `key` and `signature`.
pub fn sign_description(
    key: &commonfabric_core_identity::SigningKey,
    authority: &str,
    body: &mut Value,
) -> Result<(), commonfabric_core_identity::IdentityError> {
    let signature = key.try_sign_bare(&description_bytes(authority, body))?;
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    body["key"] = hex(key.public_key()).into();
    body["signature"] = hex(&signature).into();
    Ok(())
}

/// Takes `key` and `signature` out of a description and verifies what is
/// left for `authority`. The key has to be the one the description's
/// `identity` is derived from.
pub fn verify_description(
    authority: &str,
    body: &mut Value,
) -> Result<(), commonfabric_core_identity::IdentityError> {
    use commonfabric_core_identity::IdentityError;
    let mut take = |name: &str, len: usize| {
        let text = body.as_object_mut()?.remove(name)?;
        let text = text.as_str()?;
        (text.len() == len * 2 && text.is_ascii()).then(|| {
            (0..text.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&text[i..i + 2], 16))
                .collect::<Result<Vec<u8>, _>>()
                .ok()
        })?
    };
    let key = take("key", crate::session::PUBLIC_KEY_BYTES).ok_or(IdentityError::InvalidLength)?;
    let signature =
        take("signature", crate::session::SIGNATURE_BYTES).ok_or(IdentityError::InvalidLength)?;
    let key = key.as_slice().try_into().expect("length checked");
    let signer = commonfabric_core_identity::verify_signature(
        key,
        &description_bytes(authority, body),
        &signature,
    )?;
    if body["identity"].as_str() != Some(signer.as_str()) {
        return Err(IdentityError::KeyMismatch);
    }
    Ok(())
}

/// Signs the statement of an `open` and returns the `COSE_Sign1` that the
/// `open` carries as its signature (CONN-8).
pub fn open_proof(
    key: &commonfabric_core_identity::SigningKey,
    nonce: &Nonce,
    identity: &str,
    authority: &str,
) -> Result<Vec<u8>, commonfabric_core_identity::IdentityError> {
    sign_open(key, &open_bytes(nonce, identity, authority))
}

/// Signs `statement` as [`open_proof`] signs the statement of an `open`.
pub fn sign_open(
    key: &commonfabric_core_identity::SigningKey,
    statement: &[u8],
) -> Result<Vec<u8>, commonfabric_core_identity::IdentityError> {
    let signature = key.try_sign_bare(&crate::cose::to_be_signed(statement))?;
    Ok(crate::cose::sign1(&signature))
}

pub fn welcome_bytes(nonce: &Nonce, principal: &str) -> Vec<u8> {
    [
        b"cf-row/welcome-v2\0".as_slice(),
        nonce,
        principal.as_bytes(),
    ]
    .concat()
}

/// Verifies the signature of a `welcome` with the key the connection's
/// first `welcome` carried, as a client that holds the deployment's
/// identifier does (CONN-9).
pub fn verify_welcome(
    deployment: &str,
    client_nonce: &Nonce,
    principal: &str,
    server_key: &[u8],
    signature: &[u8],
) -> Result<(), commonfabric_core_identity::IdentityError> {
    use commonfabric_core_identity::IdentityError;
    let key = server_key
        .try_into()
        .map_err(|_| IdentityError::InvalidLength)?;
    let signer = commonfabric_core_identity::verify_signature(
        key,
        &welcome_bytes(client_nonce, principal),
        signature,
    )?;
    if signer.as_str() != deployment {
        return Err(IdentityError::KeyMismatch);
    }
    Ok(())
}

pub fn renew_bytes(nonce: &Nonce) -> Vec<u8> {
    [b"cf-row/renew-v2\0".as_slice(), nonce].concat()
}

/// Signs compact JSON in lexicographic key order, with the authority delimited
/// separately from the description. The signature field is added afterward.
pub fn description_bytes(authority: &str, body: &Value) -> Vec<u8> {
    [
        b"cf-row/description-v2\0".as_slice(),
        authority.as_bytes(),
        b"\0",
        body.to_string().as_bytes(),
    ]
    .concat()
}
