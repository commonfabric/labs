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

/// Signs a description for `authority`, and adds the signature to it as the
/// members of a JSON Web Signature
/// ([`jose`](commonfabric_core_identity::jose)): `protected`, the
/// deployment's key as the `jwk` of `header`, and `signature`. A description
/// is written with the members of every object in the order of their names.
pub fn sign_description(
    key: &commonfabric_core_identity::SigningKey,
    authority: &str,
    body: &mut Value,
) -> Result<(), commonfabric_core_identity::IdentityError> {
    use commonfabric_core_identity::jose;
    let signature = jose::sign(key, &description_bytes(authority, body))?;
    body["protected"] = jose::PROTECTED.into();
    body["header"] = serde_json::json!({ "jwk": {
        "alg": jose::ALGORITHM,
        "kty": jose::KEY_TYPE,
        "pub": jose::base64url(key.public_key()),
    } });
    body["signature"] = signature.into();
    Ok(())
}

/// The `header` of a description's signature, which holds the deployment's
/// key and nothing else.
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DescriptionHeader {
    jwk: DescriptionKey,
}

#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct DescriptionKey {
    alg: String,
    kty: String,
    r#pub: String,
}

/// Takes `protected`, `header` and `signature` out of a description and
/// verifies what is left for `authority`. The key has to be the one the
/// description's `identity` is derived from.
pub fn verify_description(
    authority: &str,
    body: &mut Value,
) -> Result<(), commonfabric_core_identity::IdentityError> {
    use commonfabric_core_identity::{IdentityError, jose::Jws};
    let mut take = |name: &str| body.as_object_mut()?.remove(name);
    let (Some(Value::String(protected)), Some(header), Some(Value::String(signature))) =
        (take("protected"), take("header"), take("signature"))
    else {
        return Err(IdentityError::InvalidLength);
    };
    let DescriptionHeader { jwk } =
        serde_json::from_value(header).map_err(|_| IdentityError::InvalidLength)?;
    let signer = Jws {
        protected: &protected,
        key_type: &jwk.kty,
        algorithm: &jwk.alg,
        public_key: &jwk.r#pub,
        signature: &signature,
    }
    .verify(&description_bytes(authority, body))?;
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
    let signature = key.try_sign(&crate::cose::to_be_signed(statement))?;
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

/// Returns the payload of a description's signature: compact JSON in
/// lexicographic key order, with the authority delimited separately from the
/// description. The members of the signature are added afterward.
pub fn description_bytes(authority: &str, body: &Value) -> Vec<u8> {
    [
        b"cf-row/description-v2\0".as_slice(),
        authority.as_bytes(),
        b"\0",
        body.to_string().as_bytes(),
    ]
    .concat()
}
