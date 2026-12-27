//! Mints versioned, opaque identities from compiler- and host-provided causes.

use std::{error::Error, fmt, str::FromStr};

use hmac::{Hmac, Mac};
use sha2::Sha256;

const DOMAIN: &[u8] = b"cf-row-identity/v1\0";
const EVENT_DOMAIN: &[u8] = b"cf-row-identity/v2\0";

/// The bytes of an event's time in whole seconds. They last for 34,000 years.
const TIME_BYTES: usize = 5;

const TEXT_TAG: &str = "cfrow1:";

/// An opaque row identity in the version 1 text form. Comparison orders its
/// bytes, which puts identities that begin with an earlier time first.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct Id([u8; 32]);

impl Id {
    /// Decodes an identity from a binary row identity field.
    pub fn from_bytes(bytes: [u8; 32]) -> Self {
        Self(bytes)
    }

    /// Returns the stored bytes without their text version prefix.
    pub fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }
}

impl fmt::Display for Id {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(TEXT_TAG)?;
        for byte in self.0 {
            write!(formatter, "{byte:02x}")?;
        }
        Ok(())
    }
}

/// A string outside the version 1 identifier format.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct InvalidId;

impl fmt::Display for InvalidId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("Expected a canonical compiled-row version 1 identifier")
    }
}

impl Error for InvalidId {}

impl FromStr for Id {
    type Err = InvalidId;

    fn from_str(text: &str) -> Result<Self, Self::Err> {
        fn hex(digit: u8) -> Result<u8, InvalidId> {
            match digit {
                b'0'..=b'9' => Ok(digit - b'0'),
                b'a'..=b'f' => Ok(digit - b'a' + 10),
                _ => Err(InvalidId),
            }
        }

        let body = text.strip_prefix(TEXT_TAG).ok_or(InvalidId)?.as_bytes();
        if body.len() != 64 {
            return Err(InvalidId);
        }
        let mut bytes = [0; 32];
        for (output, input) in bytes.iter_mut().zip(body.as_chunks::<2>().0) {
            *output = (hex(input[0])? << 4) | hex(input[1])?;
        }
        Ok(Self(bytes))
    }
}

/// A permanent identifier assigned to one allocation site by the compiler.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct SiteId(pub [u8; 32]);

/// A state row's storage partition.
pub enum Partition<'a> {
    Space,
    User(&'a [u16]),
    Session(&'a [u16]),
}

/// The comparable scalar and tuple keys supported by this identity codec.
pub enum IdentityKey<'a> {
    /// An optional stored field whose value is `undefined`.
    Absent,
    Boolean(bool),
    Integer(i64),
    Number(f64),
    String(&'a [u16]),
    Identifier(Id),
    Tuple(&'a [IdentityKey<'a>]),
    Decimal {
        coefficient: i64,
        scale: u32,
    },
    Principal(&'a [u16]),
    Bytes(&'a [u8]),
    Time(i64),
    Date(i64),
}

/// The operand that determines a derived row's identity.
pub enum Derivation<'a> {
    Input(Id),
    Join { left: Id, right: Option<Id> },
    Group(IdentityKey<'a>),
    Distinct(IdentityKey<'a>),
    SubKey { input: Id, key: IdentityKey<'a> },
}

/// One canonical cause assembled by the verifier-approved execution path.
pub enum Cause<'a> {
    /// A handler allocation or an instance application.
    Created {
        ingress: u64,
        site: SiteId,
        ordinal: u64,
    },
    State {
        owner: Id,
        site: SiteId,
        partition: Partition<'a>,
    },
    Occurrence {
        collection: Id,
        ingress: u64,
        ordinal: u64,
    },
    Derived {
        site: SiteId,
        from: Derivation<'a>,
    },
}

/// The mint for a single space, with its secret key confined to the host.
pub struct SpaceIdentity(Hmac<Sha256>);

impl SpaceIdentity {
    /// Initializes the mint from a secret 32-byte key provisioned for the space.
    pub fn new(secret: &[u8; 32]) -> Self {
        Self(Hmac::new_from_slice(secret).expect("HMAC accepts every 32-byte key"))
    }

    /// Domain-separated authentication for the host's canonical upload record.
    pub fn upload_code(&self, record: &[u8]) -> Hmac<Sha256> {
        let mut code = self.0.clone();
        code.update(b"cf-upload/v1\0");
        code.update(record);
        code
    }

    fn mac(&self, cause: &Cause<'_>) -> Hmac<Sha256> {
        let mut hash = self.0.clone();
        hash.update(DOMAIN);
        encode(cause, |bytes| hash.update(bytes));
        hash
    }
}

/// Distinguishes a repeated input of a flattened union (VIEW-87).
/// The first occurrence keeps its incoming identity.
pub fn union_duplicate(space: &SpaceIdentity, node: usize, input: Id, branch: usize) -> Id {
    // A window over a union can pass a duplicate into another union.
    let mut site = *b"commonfabric/union/occurrence/v1";
    site[24..].copy_from_slice(&(node as u64).to_be_bytes());
    mint(
        space,
        &Cause::Derived {
            site: SiteId(site),
            from: Derivation::SubKey {
                input,
                key: IdentityKey::Integer(branch as i64),
            },
        },
    )
}

/// Mints a stable identifier for a cause in one space.
pub fn mint(space: &SpaceIdentity, cause: &Cause<'_>) -> Id {
    Id(space.mac(cause).finalize().into_bytes().into())
}

/// Mints an identifier for a row, instance, captured verb handle, or occurrence
/// a handler creates. The event's time in whole seconds comes first, so a table
/// ordered by identifier adds the rows of new events in one place (DATA-17).
/// The keyed hash of the time and the cause fills the other 27 bytes.
pub fn mint_in_event(space: &SpaceIdentity, seconds: i64, cause: &Cause<'_>) -> Id {
    let seconds = seconds.clamp(0, (1 << (8 * TIME_BYTES)) - 1).to_be_bytes();
    let time = &seconds[seconds.len() - TIME_BYTES..];
    let mut hash = space.0.clone();
    hash.update(EVENT_DOMAIN);
    hash.update(time);
    encode(cause, |bytes| hash.update(bytes));
    let mut id = [0; 32];
    id[..TIME_BYTES].copy_from_slice(time);
    id[TIME_BYTES..].copy_from_slice(&hash.finalize().into_bytes()[..32 - TIME_BYTES]);
    Id(id)
}

fn encode(cause: &Cause<'_>, mut out: impl FnMut(&[u8])) {
    match cause {
        Cause::Created {
            ingress,
            site,
            ordinal,
        } => {
            out(&[0]);
            out(&ingress.to_be_bytes());
            out(&site.0);
            out(&ordinal.to_be_bytes());
        }
        Cause::State {
            owner,
            site,
            partition,
        } => {
            out(&[1]);
            out(owner.as_bytes());
            out(&site.0);
            match partition {
                Partition::Space => out(&[0]),
                Partition::User(key) => {
                    out(&[1]);
                    text(key, &mut out);
                }
                Partition::Session(key) => {
                    out(&[2]);
                    text(key, &mut out);
                }
            }
        }
        Cause::Occurrence {
            collection,
            ingress,
            ordinal,
        } => {
            out(&[2]);
            out(collection.as_bytes());
            out(&ingress.to_be_bytes());
            out(&ordinal.to_be_bytes());
        }
        Cause::Derived { site, from } => {
            out(&[3]);
            out(&site.0);
            match from {
                Derivation::Input(input) => {
                    out(&[0]);
                    out(input.as_bytes());
                }
                Derivation::Join { left, right } => {
                    out(&[1]);
                    out(left.as_bytes());
                    match right {
                        Some(right) => {
                            out(&[1]);
                            out(right.as_bytes());
                        }
                        None => out(&[0]),
                    }
                }
                Derivation::Group(key) => {
                    out(&[2]);
                    encode_key(key, &mut out);
                }
                Derivation::Distinct(key) => {
                    out(&[3]);
                    encode_key(key, &mut out);
                }
                Derivation::SubKey { input, key } => {
                    out(&[4]);
                    out(input.as_bytes());
                    encode_key(key, &mut out);
                }
            }
        }
    }
}

fn text(units: &[u16], out: &mut impl FnMut(&[u8])) {
    out(&(units.len() as u64).to_be_bytes());
    for unit in units {
        out(&unit.to_be_bytes());
    }
}

/// The canonical bytes of a key. Two keys have the same bytes only if they
/// are equal, and no key's bytes begin with another's.
pub fn key_bytes(key: &IdentityKey<'_>) -> Vec<u8> {
    let mut bytes = Vec::new();
    encode_key(key, &mut |part| bytes.extend_from_slice(part));
    bytes
}

fn encode_key(key: &IdentityKey<'_>, out: &mut impl FnMut(&[u8])) {
    let IdentityKey::Tuple(keys) = key else {
        return encode_scalar_key(key, out);
    };
    out(&[6]);
    out(&(keys.len() as u64).to_be_bytes());
    let mut stack = vec![keys.iter()];
    while let Some(keys) = stack.last_mut() {
        match keys.next() {
            Some(IdentityKey::Tuple(keys)) => {
                out(&[6]);
                out(&(keys.len() as u64).to_be_bytes());
                stack.push(keys.iter());
            }
            Some(key) => encode_scalar_key(key, out),
            None => {
                stack.pop();
            }
        }
    }
}

fn encode_scalar_key(key: &IdentityKey<'_>, out: &mut impl FnMut(&[u8])) {
    match key {
        IdentityKey::Absent => out(&[0]),
        IdentityKey::Boolean(b) => out(&[1, u8::from(*b)]),
        IdentityKey::Integer(i) => {
            out(&[2]);
            out(&i.to_be_bytes());
        }
        IdentityKey::Number(n) => {
            out(&[3]);
            let bits = if *n == 0.0 {
                0
            } else {
                crate::canonical_number_bits(*n)
            };
            out(&bits.to_be_bytes());
        }
        IdentityKey::String(units) => {
            out(&[4]);
            text(units, out);
        }
        IdentityKey::Identifier(id) => {
            out(&[5]);
            out(id.as_bytes());
        }
        IdentityKey::Tuple(_) => unreachable!("tuple keys are traversed by encode_key"),
        IdentityKey::Decimal { coefficient, scale } => {
            let (mut coefficient, mut scale) = (*coefficient, *scale);
            if coefficient == 0 {
                scale = 0;
            }
            while scale > 0 && coefficient % 10 == 0 {
                coefficient /= 10;
                scale -= 1;
            }
            out(&[7]);
            out(&coefficient.to_be_bytes());
            out(&scale.to_be_bytes());
        }
        IdentityKey::Principal(units) => {
            out(&[8]);
            text(units, out);
        }
        IdentityKey::Bytes(bytes) => {
            out(&[9]);
            out(&(bytes.len() as u64).to_be_bytes());
            out(bytes);
        }
        IdentityKey::Time(ticks) => {
            out(&[10]);
            out(&ticks.to_be_bytes());
        }
        IdentityKey::Date(days) => {
            out(&[11]);
            out(&days.to_be_bytes());
        }
    }
}

/// Computes a blob address over the exact bytes supplied.
pub fn content_hash(bytes: &[u8]) -> [u8; 32] {
    use sha2::Digest;
    Sha256::digest(bytes).into()
}

/// The canonical principal text is public and independent of the space mint.
pub fn home_space(principal: impl AsRef<[u8]>) -> [u8; 32] {
    use sha2::Digest;
    Sha256::new()
        .chain_update(b"cf-row-home/v1\0")
        .chain_update(principal.as_ref())
        .finalize()
        .into()
}

#[cfg(test)]
mod tests;
