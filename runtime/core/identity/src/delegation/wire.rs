//! Canonical little-endian payloads. Each domain fixes the field order,
//! DIDs are fixed ASCII, and lengths count bytes or elements. A record is a
//! `COSE_Sign1` that carries the payload, and then the key that signed it.
//! RULING-PENDING(IDENT-5) RULING-PENDING(IDENT-23)

use super::*;
use crate::{DID_LEN, Signature, cose};

/// The purpose of the signed bytes of a delegation.
const DELEGATION: &[u8] = b"cf-row/delegation-v2\0";
const REVOCATION: &[u8] = b"cf-row/revocation-v2\0";
/// The purposes an earlier build wrote, with the record each opens. Such a
/// record opened with its purpose and held no `COSE_Sign1`. It is refused,
/// and the reader logs why.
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

/// Whether a record that carries `payload` bytes fits the frame limit.
pub(crate) fn fits(payload: usize) -> bool {
    payload <= MAX_BYTES && cose::record_len(payload) <= MAX_BYTES
}

fn signature(bytes: &[u8]) -> Result<&Signature> {
    bytes.try_into().map_err(|_| Invalid)
}

/// Writes the `COSE_Sign1` that carries `payload`, and then the key that
/// signed it.
pub(crate) fn signed(payload: &[u8], signed_by: &[u8], key: &PublicKey) -> Result<Vec<u8>> {
    if !fits(payload.len()) {
        return Err(Invalid);
    }
    Ok(cose::record(payload, signature(signed_by)?, key))
}

/// Returns the payload and the signature of a record, and the bytes after
/// its `COSE_Sign1`, which hold the key where the record carries one.
pub(crate) fn open(bytes: &[u8]) -> Result<(&[u8], Vec<u8>, &[u8])> {
    if bytes.len() > MAX_BYTES {
        return Err(Invalid);
    }
    if let Some((_, record)) = PREVIOUS
        .iter()
        .find(|(purpose, _)| bytes.starts_with(purpose))
    {
        crate::warn_old_style(record);
    }
    let (payload, signature, rest) = cose::read_sign1_with(bytes).ok_or(Invalid)?;
    Ok((payload, signature.to_vec(), rest))
}

/// Returns the key that ends a record.
pub(crate) fn key(rest: &[u8]) -> Result<Box<PublicKey>> {
    cose::read_key(rest)
        .map(|key| Box::new(*key))
        .ok_or(Invalid)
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

    /// Returns the purpose and the fields, which are the payload of the
    /// delegation's `COSE_Sign1`.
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
        if !fits(out.len()) {
            return Err(Invalid);
        }
        Ok(out)
    }

    /// Returns what the signature covers: the `Sig_structure` of the
    /// `COSE_Sign1` whose payload is [`Self::signing_bytes`].
    pub fn to_be_signed(&self) -> Result<Vec<u8>> {
        Ok(cose::to_be_signed(&self.signing_bytes()?))
    }

    /// Writes the `COSE_Sign1` and then the issuer's key.
    pub fn encode(&self) -> Result<Vec<u8>> {
        signed(&self.signing_bytes()?, &self.signature, &self.issuer_key)
    }

    /// Encodes for a reader that already holds the issuer's key: the
    /// `COSE_Sign1` alone, with no key after it.
    pub fn encode_detached(&self) -> Result<Vec<u8>> {
        Ok(cose::sign1_with(
            &self.signing_bytes()?,
            signature(&self.signature)?,
        ))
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
        let (payload, signature, rest) = open(bytes)?;
        let mut r = Reader::new(payload, DELEGATION)?;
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
        r.end()?;
        let issuer_key = match key_of {
            Some(key_of) if rest.is_empty() => Box::new(key_of(&issuer).ok_or(Invalid)?),
            Some(_) => return Err(Invalid),
            None => key(rest)?,
        };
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
    /// Returns the purpose and the fields, which are the payload of the
    /// revocation's `COSE_Sign1`.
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

    /// Returns what the signature covers: the `Sig_structure` of the
    /// `COSE_Sign1` whose payload is [`Self::signing_bytes`].
    pub fn to_be_signed(&self) -> Vec<u8> {
        cose::to_be_signed(&self.signing_bytes())
    }

    /// Writes the `COSE_Sign1` and then the signer's key.
    pub fn encode(&self) -> Result<Vec<u8>> {
        signed(&self.signing_bytes(), &self.signature, &self.key)
    }

    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let (payload, signature, rest) = open(bytes)?;
        let mut r = Reader::new(payload, REVOCATION)?;
        let issuer = r.did()?;
        let target = if r.flag()? {
            Target::Delegate(r.did()?)
        } else {
            Target::Id(r.fixed()?)
        };
        r.end()?;
        Ok(Self {
            issuer,
            target,
            key: key(rest)?,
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

    pub(crate) fn end(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(Invalid)
        }
    }
}
