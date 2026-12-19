//! Canonical little-endian payloads. Each domain fixes the field order,
//! DIDs are fixed ASCII, lengths count bytes or elements, and a signature
//! and the key that made it are fixed-width suffixes. RULING-PENDING(IDENT-5)
//! RULING-PENDING(IDENT-23)

use super::*;
use crate::{DID_LEN, PUBLIC_KEY_LEN, SIGNATURE_LEN};

/// The purpose of the signed bytes of a delegation.
const DELEGATION: &[u8] = b"cf-row/delegation-v2\0";
const REVOCATION: &[u8] = b"cf-row/revocation-v2\0";
/// The purposes an earlier build wrote, with the record each opens. A
/// record that opens with one is refused, and the reader logs why.
const PREVIOUS: [(&[u8], &str); 3] = [
    (b"cf-row/delegation\0", "a delegation"),
    (b"cf-row/revocation\0", "a revocation"),
    (b"cf-row/follow\0", "a release statement"),
];
const SCOPE: &[u8] = b"cf-row/scope\0";
pub(crate) const MAX_ITEMS: usize = 65_536;
pub(crate) const MAX_BYTES: usize = 16 * 1024 * 1024 + 64;

fn sorted<T: Ord>(items: &[T]) -> bool {
    items.len() <= MAX_ITEMS && items.windows(2).all(|pair| pair[0] < pair[1])
}

fn list<T>(out: &mut Vec<u8>, values: Option<&[T]>, write: impl Fn(&mut Vec<u8>, &T)) {
    out.push(values.is_some() as u8);
    if let Some(values) = values {
        out.extend((values.len() as u32).to_le_bytes());
        for value in values {
            write(out, value);
        }
    }
}

impl<T> Covered<T> {
    pub(super) fn items(&self) -> Option<&[T]> {
        match self {
            Self::All => None,
            Self::Only(items) => Some(items),
        }
    }
}

impl Scope {
    pub(super) fn validate(&self) -> Result<()> {
        if self.spaces.items().is_some_and(|v| !sorted(v))
            || self.reads.as_deref().is_some_and(|v| !sorted(v))
            || self.verbs.items().is_some_and(|v| {
                !sorted(v)
                    || v.iter()
                        .any(|(_, name)| name.is_empty() || name.len() > MAX_ITEMS)
            })
        {
            return Err(Invalid);
        }
        Ok(())
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut out = SCOPE.to_vec();
        let did = |out: &mut Vec<u8>, id: &MlDsa65Did| out.extend(id.as_str().as_bytes());
        list(&mut out, self.spaces.items(), did);
        out.push(self.role as u8);
        list(&mut out, self.verbs.items(), |out, (lineage, name)| {
            out.extend(lineage);
            out.extend((name.len() as u32).to_le_bytes());
            out.extend(name.as_bytes());
        });
        list(&mut out, self.reads.as_deref(), did);
        out.push(self.further as u8);
        if out.len() > MAX_BYTES {
            return Err(Invalid);
        }
        Ok(out)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes, SCOPE)?;
        let scope = Self {
            spaces: r.list(Reader::did)?.map_or(Covered::All, Covered::Only),
            role: match r.byte()? {
                0 => Role::Sender,
                1 => Role::Reader,
                2 => Role::Writer,
                3 => Role::Owner,
                _ => return Err(Invalid),
            },
            verbs: r
                .list(|r| {
                    let lineage = r.fixed()?;
                    let n = r.count()?;
                    let name = str::from_utf8(r.take(n)?).map_err(|_| Invalid)?;
                    Ok((lineage, name.to_owned()))
                })?
                .map_or(Covered::All, Covered::Only),
            reads: r.list(Reader::did)?,
            further: r.flag()?,
        };
        if !r.0.is_empty() {
            return Err(Invalid);
        }
        scope.validate()?;
        Ok(scope)
    }
}

/// Appends the signature, alone, and then the key that made it.
pub(crate) fn signed(mut bytes: Vec<u8>, signature: &[u8], key: &PublicKey) -> Result<Vec<u8>> {
    if signature.len() != SIGNATURE_LEN || bytes.len() + SIGNATURE_LEN + PUBLIC_KEY_LEN > MAX_BYTES
    {
        return Err(Invalid);
    }
    bytes.extend(signature);
    bytes.extend(key);
    Ok(bytes)
}

/// Distinct decoders keep a read grant out of the acting chain.
pub trait WireKind: Copy {
    fn tag(self) -> u8;
    fn decode_tag(tag: u8) -> Result<Self>;
}

impl WireKind for Kind {
    fn tag(self) -> u8 {
        self as u8
    }

    fn decode_tag(tag: u8) -> Result<Self> {
        match tag {
            0 => Ok(Self::Represents),
            1 => Ok(Self::ActsFor),
            _ => Err(Invalid),
        }
    }
}

impl WireKind for ReadsFor {
    fn tag(self) -> u8 {
        2
    }

    fn decode_tag(tag: u8) -> Result<Self> {
        (tag == Self.tag()).then_some(Self).ok_or(Invalid)
    }
}

impl<K: WireKind> SignedDelegation<K> {
    fn validate(&self) -> Result<()> {
        if !self.holds_at(self.not_before)
            || (self.kind.tag() == ReadsFor.tag() && self.scope.role != Role::Reader)
        {
            return Err(Invalid);
        }
        Ok(())
    }

    pub fn signing_bytes(&self) -> Result<Vec<u8>> {
        self.validate()?;
        let mut out = DELEGATION.to_vec();
        out.extend(self.id);
        out.extend(self.issuer.as_str().as_bytes());
        out.extend(self.delegate.as_str().as_bytes());
        out.push(self.kind.tag());
        let scope = self.scope.encode()?;
        out.extend((scope.len() as u32).to_le_bytes());
        out.extend(scope);
        out.extend(self.not_before.to_le_bytes());
        out.push(self.expires.is_some() as u8);
        if let Some(end) = self.expires {
            out.extend(end.to_le_bytes());
        }
        if out.len() + SIGNATURE_LEN + PUBLIC_KEY_LEN > MAX_BYTES {
            return Err(Invalid);
        }
        Ok(out)
    }

    /// Appends the signature and then the issuer's key to the signed bytes.
    pub fn encode(&self) -> Result<Vec<u8>> {
        signed(self.signing_bytes()?, &self.signature, &self.issuer_key)
    }

    /// Encodes for a reader that already holds the issuer's key: the signed
    /// bytes and then the signature, with no key after it.
    pub fn encode_detached(&self) -> Result<Vec<u8>> {
        let mut bytes = self.signing_bytes()?;
        if self.signature.len() != SIGNATURE_LEN {
            return Err(Invalid);
        }
        bytes.extend(&self.signature);
        Ok(bytes)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::read(bytes, None)
    }

    /// Reads what [`Self::encode_detached`] wrote. `key_of` returns the key
    /// the reader holds for an issuer. An issuer it holds no key for is
    /// refused.
    pub fn decode_detached(bytes: &[u8], key_of: KeyOf<'_>) -> Result<Self> {
        Self::read(bytes, Some(key_of))
    }

    fn read(bytes: &[u8], key_of: Option<KeyOf<'_>>) -> Result<Self> {
        let mut r = Reader::new(bytes, DELEGATION)?;
        let id = r.fixed()?;
        let issuer = r.did()?;
        let delegate = r.did()?;
        let kind = K::decode_tag(r.byte()?)?;
        let scope = {
            let n = u32::from_le_bytes(r.fixed()?) as usize;
            Scope::decode(r.take(n)?)?
        };
        let not_before = u64::from_le_bytes(r.fixed()?);
        let expires = if r.flag()? {
            Some(u64::from_le_bytes(r.fixed()?))
        } else {
            None
        };
        let signature = r.take(SIGNATURE_LEN)?.to_vec();
        let issuer_key = Box::new(match key_of {
            Some(key_of) => key_of(&issuer).ok_or(Invalid)?,
            None => r.fixed()?,
        });
        r.end()?;
        let link = Self {
            id,
            issuer,
            delegate,
            kind,
            scope,
            not_before,
            expires,
            issuer_key,
            signature,
        };
        link.validate()?;
        Ok(link)
    }
}

impl Revocation {
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut out = REVOCATION.to_vec();
        out.extend(self.issuer.as_str().as_bytes());
        match &self.target {
            Target::Id(id) => {
                out.push(0);
                out.extend(id);
            }
            Target::Delegate(key) => {
                out.push(1);
                out.extend(key.as_str().as_bytes());
            }
        }
        out
    }

    pub fn encode(&self) -> Result<Vec<u8>> {
        signed(self.signing_bytes(), &self.signature, &self.key)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut r = Reader::new(bytes, REVOCATION)?;
        let issuer = r.did()?;
        let target = if r.flag()? {
            Target::Delegate(r.did()?)
        } else {
            Target::Id(r.fixed()?)
        };
        let (signature, key) = r.signed()?;
        Ok(Self {
            issuer,
            target,
            key,
            signature,
        })
    }
}

pub(crate) struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8], domain: &[u8]) -> Result<Self> {
        if bytes.len() > MAX_BYTES {
            return Err(Invalid);
        }
        let Some(rest) = bytes.strip_prefix(domain) else {
            if let Some((_, record)) = PREVIOUS
                .iter()
                .find(|(purpose, _)| bytes.starts_with(purpose))
            {
                crate::warn_old_style(record);
            }
            return Err(Invalid);
        };
        Ok(Self(rest))
    }

    pub(crate) fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let (value, rest) = self.0.split_at_checked(n).ok_or(Invalid)?;
        self.0 = rest;
        Ok(value)
    }

    pub(crate) fn fixed<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?.try_into().map_err(|_| Invalid)
    }

    pub(crate) fn byte(&mut self) -> Result<u8> {
        Ok(self.fixed::<1>()?[0])
    }

    pub(crate) fn flag(&mut self) -> Result<bool> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(Invalid),
        }
    }

    pub(crate) fn did(&mut self) -> Result<MlDsa65Did> {
        str::from_utf8(self.take(DID_LEN)?)
            .map_err(|_| Invalid)?
            .parse()
    }

    pub(crate) fn count(&mut self) -> Result<usize> {
        let n = u32::from_le_bytes(self.fixed()?) as usize;
        (n <= MAX_ITEMS && n <= self.0.len())
            .then_some(n)
            .ok_or(Invalid)
    }

    pub(crate) fn list<T>(
        &mut self,
        item: impl Fn(&mut Self) -> Result<T>,
    ) -> Result<Option<Vec<T>>> {
        if !self.flag()? {
            return Ok(None);
        }
        (0..self.count()?)
            .map(|_| item(self))
            .collect::<Result<_>>()
            .map(Some)
    }

    /// Reads the signature and then the key that made it, which end the
    /// record.
    pub(crate) fn signed(mut self) -> Result<(Vec<u8>, Box<PublicKey>)> {
        let signature = self.take(SIGNATURE_LEN)?.to_vec();
        let key = Box::new(self.fixed()?);
        self.end()?;
        Ok((signature, key))
    }

    fn end(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Invalid)
        }
    }
}
