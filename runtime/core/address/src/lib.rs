//! Canonical deployment, space, entity and field addresses (ADDR-1 through ADDR-13).

#![forbid(unsafe_code)]

use std::fmt;

use commonfabric_core_identity::parse_mldsa65_did;
use percent_encoding::{AsciiSet, NON_ALPHANUMERIC, percent_decode_str, utf8_percent_encode};
use thiserror::Error;

mod authority;
pub use authority::Authority;

const LIMIT: usize = 2048;
const ESCAPE: &AsciiSet = &NON_ALPHANUMERIC
    .remove(b'-')
    .remove(b'.')
    .remove(b'_')
    .remove(b'~');

/// Refusal shared by malformed references and unsupported address forms.
#[derive(Clone, Copy, Debug, Eq, Error, PartialEq)]
#[error("not an address")]
pub struct NotAddress;

/// A row identifier, a name resolved in the space, or a reserved instance.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum Entity {
    Row([u8; 32]),
    Name(String),
    SpaceInstance,
    Root,
}

impl Entity {
    fn parse(text: &str) -> Result<Self, NotAddress> {
        if let Some(id) = text.strip_prefix("cfrow1:") {
            if id.bytes().any(|b| b.is_ascii_uppercase()) {
                return Err(NotAddress);
            }
            let mut bytes = [0; 32];
            hex::decode_to_slice(id, &mut bytes).map_err(|_| NotAddress)?;
            return Ok(Self::Row(bytes));
        }
        match text {
            "~space" => Ok(Self::SpaceInstance),
            "~root" => Ok(Self::Root),
            name => Ok(Self::Name(name.into())),
        }
    }
}

fn is_word(word: &str) -> bool {
    !word.is_empty()
        && word
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
}

impl fmt::Display for Entity {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Row(id) => write!(f, "cfrow1:{}", hex::encode(id)),
            Self::Name(name) => f.write_str(name),
            Self::SpaceInstance => f.write_str("~space"),
            Self::Root => f.write_str("~root"),
        }
    }
}

/// A validated address. Entity resolution and access checks belong to the server.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Address {
    authority: Authority,
    space: Option<String>,
    entity: Option<Entity>,
    tokens: Vec<String>,
}

impl Address {
    /// Builds an address from a deployment and decoded path parts.
    pub fn new(
        authority: Authority,
        space: Option<String>,
        entity: Option<Entity>,
        tokens: Vec<String>,
    ) -> Result<Self, NotAddress> {
        if let Some(did) = &space {
            parse_mldsa65_did(did).map_err(|_| NotAddress)?;
        } else if entity.is_some() {
            return Err(NotAddress);
        }
        if let Some(Entity::Name(name)) = &entity
            && (name.len() > 80 || !name.split('-').all(is_word))
        {
            return Err(NotAddress);
        }
        if (entity.is_none() && !tokens.is_empty())
            || tokens.iter().any(|t| matches!(t.as_str(), "" | "." | ".."))
        {
            return Err(NotAddress);
        }
        let address = Self {
            authority,
            space,
            entity,
            tokens,
        };
        if address.to_string().len() > LIMIT {
            return Err(NotAddress);
        }
        Ok(address)
    }

    /// Returns the deployment location.
    pub fn authority(&self) -> &Authority {
        &self.authority
    }

    /// Returns the canonical space DID for addresses inside a deployment.
    pub fn space(&self) -> Option<&str> {
        self.space.as_deref()
    }

    /// Returns the designation within the space, if present.
    pub fn entity(&self) -> Option<&Entity> {
        self.entity.as_ref()
    }

    /// Returns decoded export or field names and indexes in path order.
    pub fn tokens(&self) -> &[String] {
        &self.tokens
    }

    /// Writes the ADDR-11 representation used for storage and messages.
    pub fn to_canonical_string(&self) -> String {
        self.to_string()
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "cf://{}", self.authority)?;
        if let Some(space) = &self.space {
            write!(f, "/{space}")?;
        }
        if let Some(entity) = &self.entity {
            write!(f, "/{entity}")?;
        }
        for token in &self.tokens {
            write!(f, "/{}", utf8_percent_encode(token, ESCAPE))?;
        }
        Ok(())
    }
}

/// Encodes the complete address as a single component of a product link (ADDR-21).
pub fn encode_link_component(address: &Address) -> String {
    utf8_percent_encode(&address.to_string(), ESCAPE).to_string()
}

/// Reads canonical bytes only, including the TLS port and escaping rules.
pub fn parse_strict(input: &str) -> Result<Address, NotAddress> {
    if input.len() > LIMIT {
        return Err(NotAddress);
    }
    let address = parse_lenient(input, None)?;
    if address.to_string() != input {
        return Err(NotAddress);
    }
    Ok(address)
}

/// Reads a typed address, resolving a relative path against a canonical base.
pub fn parse_lenient(input: &str, base: Option<&Address>) -> Result<Address, NotAddress> {
    if input.contains(['?', '#', '@']) || input.starts_with("//") {
        return Err(NotAddress);
    }
    let canonical;
    let mut segments = Vec::new();
    let (authority, path) = if let Some((scheme, rest)) = input.split_once("://")
        && scheme.eq_ignore_ascii_case("cf")
    {
        let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
        (Authority::parse(host)?, path)
    } else {
        let base = base.ok_or(NotAddress)?;
        if input.is_empty() {
            return Ok(base.clone());
        }
        let path = if let Some(rooted) = input.strip_prefix('/') {
            rooted
        } else {
            // RFC 3986 section 5.2.3 replaces the final segment. Keep escaped
            // slashes inside the segment until the whole path is resolved.
            if input.split('/').next().unwrap_or_default().contains(':') {
                return Err(NotAddress);
            }
            canonical = base.to_string();
            segments.extend(canonical.split('/').skip(3));
            segments.pop();
            input
        };
        (base.authority.clone(), path)
    };

    for segment in path.split_terminator('/') {
        match segment {
            "" => return Err(NotAddress),
            "." => continue,
            ".." => {
                // Even a segment removed by RFC 3986 resolution must be
                // well-formed. A space or row identifier can contain colons.
                if let Some(removed) = segments.pop() {
                    decode(removed, ":")?;
                }
            }
            _ => segments.push(segment),
        }
    }
    let mut segments = segments.into_iter();
    let space = segments.next().map(str::to_owned);
    let entity = segments.next().map(Entity::parse).transpose()?;
    let tokens = segments.map(|s| decode(s, "")).collect::<Result<_, _>>()?;
    Address::new(authority, space, entity, tokens)
}

/// Validates the raw alphabet before decoding so a malformed percent escape
/// cannot become literal data.
fn decode(text: &str, extra: &str) -> Result<String, NotAddress> {
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            for _ in 0..2 {
                if !bytes.next().is_some_and(|digit| digit.is_ascii_hexdigit()) {
                    return Err(NotAddress);
                }
            }
        } else if !b.is_ascii_alphanumeric()
            && !b"-._~".contains(&b)
            && !extra.as_bytes().contains(&b)
        {
            return Err(NotAddress);
        }
    }
    percent_decode_str(text)
        .decode_utf8()
        .map(|s| s.into_owned())
        .map_err(|_| NotAddress)
}
