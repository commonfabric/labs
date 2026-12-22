//! Canonical little-endian payloads. Each domain fixes the field order,
//! DIDs are fixed ASCII, and lengths count bytes or elements. A record is a
//! `COSE_Sign1` that carries the payload, and then the key that signed it.
//! RULING-PENDING(IDENT-5) RULING-PENDING(IDENT-23)

use super::*;
use crate::{DID_LEN, Form, PRINCIPAL_SIGNATURE_LEN, PUBLIC_KEY_LEN, Signature, cose};

/// The purpose of the signed bytes of a delegation that names its server.
const DELEGATION: &[u8] = b"cf-row/delegation-v3\0";
/// The purpose of one that names none: a control statement, or a delegation
/// that a release statement or a store carries.
const UNBOUND_DELEGATION: &[u8] = b"cf-row/delegation-v2\0";
const REVOCATION: &[u8] = b"cf-row/revocation-v2\0";
/// The purposes of the earlier version ([`Form::Earlier`]). A record of that
/// version opened with its purpose and held no `COSE_Sign1`.
const EARLIER_DELEGATION: &[u8] = b"cf-row/delegation\0";
const EARLIER_REVOCATION: &[u8] = b"cf-row/revocation\0";
pub(crate) const EARLIER_FOLLOW: &[u8] = b"cf-row/follow\0";
/// Those purposes, with the record each opens. A reader that takes the
/// current form alone refuses such a record and logs why.
const PREVIOUS: [(&[u8], &str); 3] = [
    (EARLIER_DELEGATION, "a delegation"),
    (EARLIER_REVOCATION, "a revocation"),
    (EARLIER_FOLLOW, "a release statement"),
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
        // Browsing is written only where it is granted, so a scope that
        // grants none has the encoding it had before the part existed.
        if self.browse {
            out.push(1);
        }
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
            browse: match r.0 {
                [] => false,
                [1] => {
                    r.0 = &[];
                    true
                }
                _ => return Err(Invalid),
            },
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
    payload <= MAX_BYTES && cose::SignedRecord::encoded_len(payload) <= MAX_BYTES
}

/// Whether a record in `form` whose statement is `payload` bytes fits the
/// frame limit.
pub(crate) fn fits_in(form: Form, payload: usize) -> bool {
    match form {
        Form::Current => fits(payload),
        Form::Earlier => payload <= MAX_BYTES - PRINCIPAL_SIGNATURE_LEN,
    }
}

fn signature(bytes: &[u8]) -> Result<&Signature> {
    bytes.try_into().map_err(|_| Invalid)
}

/// Returns what the signature of a record in `form` covers: the
/// `Sig_structure` of the `COSE_Sign1` that carries `statement`. For a
/// record of the earlier version it is the statement itself.
pub(crate) fn covered(form: Form, statement: Vec<u8>) -> Vec<u8> {
    match form {
        Form::Current => cose::to_be_signed(&statement),
        Form::Earlier => statement,
    }
}

/// Writes a record in `form`: the `COSE_Sign1` that carries `statement`, and
/// then the key that signed it. A record of the earlier version is the
/// statement, then the key, then the signature.
pub(crate) fn write(
    form: Form,
    statement: Vec<u8>,
    key: &PublicKey,
    signed_by: &[u8],
) -> Result<Vec<u8>> {
    if !fits_in(form, statement.len()) {
        return Err(Invalid);
    }
    match form {
        Form::Current => Ok(cose::SignedRecord {
            statement: &statement,
            signature: signature(signed_by)?,
            key,
        }
        .encode()),
        Form::Earlier => {
            let mut out = statement;
            out.extend(&key[..]);
            out.extend(signature(signed_by)?);
            Ok(out)
        }
    }
}

/// The parts of a record as a reader finds them.
pub(crate) struct Opened<'a> {
    pub form: Form,
    /// The statement, which opens with the purpose of its kind and form.
    pub statement: &'a [u8],
    pub signature: Vec<u8>,
    /// The signer's key, or none where a `COSE_Sign1` has nothing after it
    /// because its reader holds the key.
    pub key: Option<Box<PublicKey>>,
}

/// Reads a record. With `stored`, bytes that open with `earlier` are a
/// record of the earlier version. Any others are a `COSE_Sign1` in the
/// current form, with the signer's key after it or with nothing after it.
pub(crate) fn read<'a>(bytes: &'a [u8], earlier: &[u8], stored: bool) -> Result<Opened<'a>> {
    if bytes.len() > MAX_BYTES {
        return Err(Invalid);
    }
    if stored && bytes.starts_with(earlier) {
        let at = bytes
            .len()
            .checked_sub(PRINCIPAL_SIGNATURE_LEN)
            .filter(|at| *at >= earlier.len())
            .ok_or(Invalid)?;
        let (statement, proof) = bytes.split_at(at);
        let (key, signature) = proof.split_at(PUBLIC_KEY_LEN);
        crate::note_earlier();
        return Ok(Opened {
            form: Form::Earlier,
            statement,
            signature: signature.to_vec(),
            key: Some(Box::new(key.try_into().map_err(|_| Invalid)?)),
        });
    }
    if let Some((_, record)) = PREVIOUS
        .iter()
        .find(|(purpose, _)| bytes.starts_with(purpose))
    {
        crate::warn_old_style(record);
    }
    let (statement, signature, rest) = cose::read_sign1_with(bytes).ok_or(Invalid)?;
    Ok(Opened {
        form: Form::Current,
        statement,
        signature: signature.to_vec(),
        key: (!rest.is_empty())
            .then(|| {
                cose::read_key(rest)
                    .map(|key| Box::new(*key))
                    .ok_or(Invalid)
            })
            .transpose()?,
    })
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
        let mut out = match (self.form, &self.server) {
            (Form::Current, Some(_)) => DELEGATION,
            (Form::Current, None) => UNBOUND_DELEGATION,
            (Form::Earlier, None) => EARLIER_DELEGATION,
            (Form::Earlier, Some(_)) => return Err(Invalid),
        }
        .to_vec();
        out.extend(self.id);
        out.extend(self.issuer.as_str().as_bytes());
        out.extend(self.delegate.as_str().as_bytes());
        if let Some(server) = &self.server {
            out.extend(server.as_str().as_bytes());
        }
        out.push(self.kind.tag());
        let scope = self.scope.encode()?;
        out.extend((scope.len() as u32).to_le_bytes());
        out.extend(scope);
        out.extend(self.not_before.to_le_bytes());
        out.push(self.expires.is_some() as u8);
        if let Some(end) = self.expires {
            out.extend(end.to_le_bytes());
        }
        if !fits_in(self.form, out.len()) {
            return Err(Invalid);
        }
        Ok(out)
    }

    /// Returns what the signature covers: the `Sig_structure` of the
    /// `COSE_Sign1` whose payload is [`Self::signing_bytes`]. For a record
    /// of the earlier version it is those bytes themselves.
    pub fn to_be_signed(&self) -> Result<Vec<u8>> {
        Ok(covered(self.form, self.signing_bytes()?))
    }

    /// Writes the `COSE_Sign1` and then the issuer's key. A record of the
    /// earlier version is written as it was read.
    pub fn encode(&self) -> Result<Vec<u8>> {
        write(
            self.form,
            self.signing_bytes()?,
            &self.issuer_key,
            &self.signature,
        )
    }

    /// Encodes for a reader that already holds the issuer's key: the
    /// `COSE_Sign1` alone, with no key after it. A record of the earlier
    /// version has no such encoding.
    pub fn encode_detached(&self) -> Result<Vec<u8>> {
        if self.form != Form::Current {
            return Err(Invalid);
        }
        Ok(cose::sign1_with(
            &self.signing_bytes()?,
            signature(&self.signature)?,
        ))
    }

    /// Reads a record in the current form, which is the only form a client
    /// may present.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::read(bytes, None, false)
    }

    /// Reads a record that a store holds, in the current form or in that of
    /// the earlier version ([`Form::Earlier`]).
    pub fn decode_stored(bytes: &[u8]) -> Result<Self> {
        Self::read(bytes, None, true)
    }

    /// Reads what [`Self::encode_detached`] wrote. `key_of` returns the key
    /// the reader holds for an issuer. An issuer it holds no key for is
    /// refused.
    pub fn decode_detached(bytes: &[u8], key_of: KeyOf<'_>) -> Result<Self> {
        Self::read(bytes, Some(key_of), false)
    }

    /// Whether the record is one of the earlier version.
    pub fn is_earlier(&self) -> bool {
        self.form == Form::Earlier
    }

    fn read(bytes: &[u8], key_of: Option<KeyOf<'_>>, stored: bool) -> Result<Self> {
        let Opened {
            form,
            statement,
            signature,
            key: held,
        } = read(bytes, EARLIER_DELEGATION, stored)?;
        let bound = form == Form::Current && statement.starts_with(DELEGATION);
        let purpose = match form {
            Form::Current if bound => DELEGATION,
            Form::Current => UNBOUND_DELEGATION,
            Form::Earlier => EARLIER_DELEGATION,
        };
        let mut r = Reader::new(statement, purpose)?;
        let id = r.fixed()?;
        let issuer = r.did()?;
        let delegate = r.did()?;
        let server = bound.then(|| r.did()).transpose()?;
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
        // A reader that holds the issuers' keys takes a record with no key
        // after it, and any other reader takes one with its key.
        let issuer_key = match (held, key_of) {
            (Some(held), None) => held,
            (None, Some(key_of)) => Box::new(key_of(&issuer).ok_or(Invalid)?),
            _ => return Err(Invalid),
        };
        let link = Self {
            id,
            issuer,
            delegate,
            server,
            kind,
            scope,
            not_before,
            expires,
            issuer_key,
            signature,
            form,
        };
        link.validate()?;
        Ok(link)
    }
}

impl Revocation {
    /// Returns the purpose and the fields, which are the payload of the
    /// revocation's `COSE_Sign1`.
    pub fn signing_bytes(&self) -> Vec<u8> {
        let mut out = match self.form {
            Form::Current => REVOCATION,
            Form::Earlier => EARLIER_REVOCATION,
        }
        .to_vec();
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
    /// For a record of the earlier version it is those bytes themselves.
    pub fn to_be_signed(&self) -> Vec<u8> {
        covered(self.form, self.signing_bytes())
    }

    /// Writes the `COSE_Sign1` and then the signer's key. A record of the
    /// earlier version is written as it was read.
    pub fn encode(&self) -> Result<Vec<u8>> {
        write(self.form, self.signing_bytes(), &self.key, &self.signature)
    }

    /// Reads a record in the current form, which is the only form a client
    /// may present.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        Self::read(bytes, false)
    }

    /// Reads a record that a store holds, or that another server forwards
    /// from its store, in the current form or in that of the earlier
    /// version ([`Form::Earlier`]).
    pub fn decode_stored(bytes: &[u8]) -> Result<Self> {
        Self::read(bytes, true)
    }

    fn read(bytes: &[u8], stored: bool) -> Result<Self> {
        let Opened {
            form,
            statement,
            signature,
            key: held,
        } = read(bytes, EARLIER_REVOCATION, stored)?;
        let purpose = match form {
            Form::Current => REVOCATION,
            Form::Earlier => EARLIER_REVOCATION,
        };
        let mut r = Reader::new(statement, purpose)?;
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
            key: held.ok_or(Invalid)?,
            signature,
            form,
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
