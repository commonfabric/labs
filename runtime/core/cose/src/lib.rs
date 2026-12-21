//! The `COSE_Sign1` (RFC 9052) forms the runtime writes, and the byte string
//! that carries a signer's key after one. Only the length of a payload
//! varies, so these functions write and read the bytes directly and no
//! general CBOR codec is involved.
//!
//! The protected header holds the algorithm alone, ML-DSA-65 (RFC 9964), and
//! the unprotected header is empty. The signature covers `Sig_structure`,
//! under the empty ML-DSA context that RFC 9964 requires. The signer's key is
//! never inside the `COSE_Sign1`: where a record carries it, it follows as a
//! byte string of its own.
//!
//! RFC 9052 requires the shortest form of a length in `Sig_structure` and
//! leaves the message free to spell one another way. A reader here accepts
//! only the shortest form, so a signed statement has one sequence of bytes
//! and one digest.

/// Size of an ML-DSA-65 signature.
pub const SIGNATURE_BYTES: usize = 3309;
/// Size of an ML-DSA-65 public key.
pub const KEY_BYTES: usize = 1952;

/// `{1: -49}`, the algorithm ML-DSA-65, as a byte string.
const PROTECTED: [u8; 5] = [0x44, 0xa1, 0x01, 0x38, 0x30];
/// Tag 18 and an array of four items.
const SIGN1_HEAD: [u8; 2] = [0xd2, 0x84];
/// An empty unprotected header.
const UNPROTECTED: u8 = 0xa0;
/// The `nil` that stands for a detached payload.
const NIL: u8 = 0xf6;
/// The head of a byte string of [`SIGNATURE_BYTES`].
const SIGNATURE_HEAD: [u8; 3] = [0x59, 0x0c, 0xed];
/// The head of a byte string of [`KEY_BYTES`].
const KEY_HEAD: [u8; 3] = [0x59, 0x07, 0xa0];
/// The head of a `COSE_Key` of three members, then the key type `AKP`, the
/// algorithm ML-DSA-65, and the label of the public key.
const COSE_KEY_HEAD: [u8; 7] = [0xa3, 0x01, 0x07, 0x03, 0x38, 0x30, 0x20];

/// Size of a `COSE_Sign1` with a detached payload.
pub const SIGN1_BYTES: usize =
    SIGN1_HEAD.len() + PROTECTED.len() + 2 + SIGNATURE_HEAD.len() + SIGNATURE_BYTES;
/// Size of the byte string that carries a key.
pub const KEY_ITEM_BYTES: usize = KEY_HEAD.len() + KEY_BYTES;
/// Size of a `COSE_Sign1` with a detached payload and the key after it.
pub const EVIDENCE_BYTES: usize = SIGN1_BYTES + KEY_ITEM_BYTES;

/// Appends the head of a byte string of `len` bytes, in its shortest form.
fn head(out: &mut Vec<u8>, len: usize) {
    match len {
        0..=23 => out.push(0x40 | len as u8),
        24..=0xff => out.extend([0x58, len as u8]),
        0x100..=0xffff => {
            out.push(0x59);
            out.extend((len as u16).to_be_bytes());
        }
        _ => {
            out.push(0x5a);
            out.extend((len as u32).to_be_bytes());
        }
    }
}

/// Size of the head [`head`] writes for a byte string of `len` bytes.
const fn head_len(len: usize) -> usize {
    match len {
        0..=23 => 1,
        24..=0xff => 2,
        0x100..=0xffff => 3,
        _ => 5,
    }
}

/// Splits a byte string off the front of `bytes`. The head has to be the
/// one [`head`] writes for that length.
fn byte_string(bytes: &[u8]) -> Option<(&[u8], &[u8])> {
    let (&first, rest) = bytes.split_first()?;
    let (len, rest) = match first {
        0x40..=0x57 => ((first & 0x1f) as usize, rest),
        0x58 => (*rest.first()? as usize, &rest[1..]),
        0x59 => {
            let (len, rest) = rest.split_first_chunk::<2>()?;
            (u16::from_be_bytes(*len) as usize, rest)
        }
        0x5a => {
            let (len, rest) = rest.split_first_chunk::<4>()?;
            (usize::try_from(u32::from_be_bytes(*len)).ok()?, rest)
        }
        _ => return None,
    };
    if head_len(len) != bytes.len() - rest.len() {
        return None;
    }
    rest.split_at_checked(len)
}

/// Returns the `Sig_structure` of a `COSE_Sign1` with no external data,
/// which is what the signature covers.
pub fn to_be_signed(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x84, 0x6a];
    out.extend(b"Signature1");
    out.extend(PROTECTED);
    out.push(0x40);
    head(&mut out, payload.len());
    out.extend(payload);
    out
}

/// Writes the tagged `COSE_Sign1` with a detached payload.
pub fn sign1(signature: &[u8; SIGNATURE_BYTES]) -> Vec<u8> {
    let mut out = Vec::with_capacity(SIGN1_BYTES);
    out.extend(SIGN1_HEAD);
    out.extend(PROTECTED);
    out.extend([UNPROTECTED, NIL]);
    out.extend(SIGNATURE_HEAD);
    out.extend(signature);
    out
}

/// Returns the signature of exactly what [`sign1`] writes, and of nothing
/// else.
pub fn read_sign1(bytes: &[u8]) -> Option<&[u8; SIGNATURE_BYTES]> {
    bytes
        .strip_prefix(&SIGN1_HEAD)?
        .strip_prefix(&PROTECTED)?
        .strip_prefix(&[UNPROTECTED, NIL])?
        .strip_prefix(&SIGNATURE_HEAD)?
        .try_into()
        .ok()
}

/// Size of what [`sign1_with`] writes for a payload of `payload` bytes.
pub const fn sign1_with_len(payload: usize) -> usize {
    SIGN1_BYTES - 1 + head_len(payload) + payload
}

/// Writes the tagged `COSE_Sign1` that carries `payload`.
pub fn sign1_with(payload: &[u8], signature: &[u8; SIGNATURE_BYTES]) -> Vec<u8> {
    let mut out = Vec::with_capacity(sign1_with_len(payload.len()) + KEY_ITEM_BYTES);
    out.extend(SIGN1_HEAD);
    out.extend(PROTECTED);
    out.push(UNPROTECTED);
    head(&mut out, payload.len());
    out.extend(payload);
    out.extend(SIGNATURE_HEAD);
    out.extend(signature);
    out
}

/// Returns the payload and the signature of what [`sign1_with`] writes, and
/// the bytes after it.
pub fn read_sign1_with(bytes: &[u8]) -> Option<(&[u8], &[u8; SIGNATURE_BYTES], &[u8])> {
    let body = bytes
        .strip_prefix(&SIGN1_HEAD)?
        .strip_prefix(&PROTECTED)?
        .strip_prefix(&[UNPROTECTED])?;
    let (payload, rest) = byte_string(body)?;
    let (signature, rest) = rest
        .strip_prefix(&SIGNATURE_HEAD)?
        .split_first_chunk::<SIGNATURE_BYTES>()?;
    Some((payload, signature, rest))
}

/// Appends the byte string that carries `key`.
pub fn push_key(out: &mut Vec<u8>, key: &[u8; KEY_BYTES]) {
    out.extend(KEY_HEAD);
    out.extend(key);
}

/// Returns the key of exactly what [`push_key`] appends.
pub fn read_key(bytes: &[u8]) -> Option<&[u8; KEY_BYTES]> {
    bytes.strip_prefix(&KEY_HEAD)?.try_into().ok()
}

/// A statement, the signature over it, and the key that made the signature:
/// what each stored record of the runtime holds. It is written as a
/// `COSE_Sign1` that carries the statement, and then the signer's key.
///
/// A delegation, a revocation, a release statement, a succession statement,
/// an endorsement and the evidence of a gesture are each one of these. They
/// differ in the statement, which opens with the purpose of its kind.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SignedRecord<'a> {
    /// The statement: a purpose, and the fields that purpose governs.
    pub statement: &'a [u8],
    /// The signature over [`SignedRecord::to_be_signed`].
    pub signature: &'a [u8; SIGNATURE_BYTES],
    /// The signer's key. The signature does not cover it.
    pub key: &'a [u8; KEY_BYTES],
}

impl<'a> SignedRecord<'a> {
    /// Pairs a statement with a signature and a key. Returns none where
    /// either has another length than its kind has.
    pub fn new(statement: &'a [u8], signature: &'a [u8], key: &'a [u8]) -> Option<Self> {
        Some(Self {
            statement,
            signature: signature.try_into().ok()?,
            key: key.try_into().ok()?,
        })
    }

    /// Size of what [`SignedRecord::encode`] writes for a statement of
    /// `statement` bytes.
    pub const fn encoded_len(statement: usize) -> usize {
        sign1_with_len(statement) + KEY_ITEM_BYTES
    }

    /// Returns what the signature covers: the `Sig_structure` of the
    /// `COSE_Sign1` that carries the statement.
    pub fn to_be_signed(&self) -> Vec<u8> {
        to_be_signed(self.statement)
    }

    /// Returns what `check` says of the signature. It is given the key, what
    /// the signature covers, and the signature, and decides whose key it has
    /// to be.
    pub fn verify(
        &self,
        check: impl FnOnce(&[u8; KEY_BYTES], &[u8], &[u8; SIGNATURE_BYTES]) -> bool,
    ) -> bool {
        check(self.key, &self.to_be_signed(), self.signature)
    }

    /// Writes the `COSE_Sign1` that carries the statement, and then the key.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = sign1_with(self.statement, self.signature);
        push_key(&mut out, self.key);
        out
    }

    /// Returns the parts of exactly what [`SignedRecord::encode`] writes.
    pub fn read(bytes: &'a [u8]) -> Option<Self> {
        let (statement, signature, rest) = read_sign1_with(bytes)?;
        Some(Self {
            statement,
            signature,
            key: read_key(rest)?,
        })
    }
}

/// Writes a `COSE_Sign1` with a detached payload, and then the signer's key.
pub fn evidence(signature: &[u8; SIGNATURE_BYTES], key: &[u8; KEY_BYTES]) -> Vec<u8> {
    let mut out = sign1(signature);
    push_key(&mut out, key);
    out
}

/// Returns the signature and the key of exactly what [`evidence`] writes.
pub fn read_evidence(bytes: &[u8]) -> Option<(&[u8; SIGNATURE_BYTES], &[u8; KEY_BYTES])> {
    let (sign1, key) = bytes.split_at_checked(SIGN1_BYTES)?;
    Some((read_sign1(sign1)?, read_key(key)?))
}

/// Returns the `COSE_Key` of an ML-DSA-65 public key with its required
/// members alone (RFC 9964), in the deterministic encoding. Its SHA-256
/// digest is the key's thumbprint (RFC 9679).
pub fn cose_key(key: &[u8; KEY_BYTES]) -> Vec<u8> {
    let mut out = Vec::with_capacity(COSE_KEY_HEAD.len() + KEY_ITEM_BYTES);
    out.extend(COSE_KEY_HEAD);
    push_key(&mut out, key);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIGNATURE: [u8; SIGNATURE_BYTES] = [7; SIGNATURE_BYTES];
    const KEY: [u8; KEY_BYTES] = [9; KEY_BYTES];

    /// A record whose statement is `hi`.
    fn hi() -> SignedRecord<'static> {
        SignedRecord {
            statement: b"hi",
            signature: &SIGNATURE,
            key: &KEY,
        }
    }

    #[test]
    fn writes_the_structures_rfc_9052_defines() {
        assert_eq!(
            to_be_signed(b"hi"),
            [
                &[0x84, 0x6a][..],
                b"Signature1",
                &[0x44, 0xa1, 0x01, 0x38, 0x30, 0x40, 0x42],
                b"hi"
            ]
            .concat()
        );
        assert_eq!(to_be_signed(&[0; 24])[18..20], [0x58, 24]);
        assert_eq!(to_be_signed(&[0; 300])[18..21], [0x59, 0x01, 0x2c]);
        assert_eq!(
            to_be_signed(&vec![0; 0x10000])[18..23],
            [0x5a, 0x00, 0x01, 0x00, 0x00]
        );
        let message = sign1(&SIGNATURE);
        assert_eq!(message.len(), SIGN1_BYTES);
        assert_eq!(
            message[..12],
            [
                0xd2, 0x84, 0x44, 0xa1, 0x01, 0x38, 0x30, 0xa0, 0xf6, 0x59, 0x0c, 0xed
            ]
        );
        assert_eq!(read_sign1(&message), Some(&SIGNATURE));
    }

    #[test]
    fn reads_no_other_detached_encoding() {
        let message = sign1(&SIGNATURE);
        assert_eq!(read_sign1(&message[..message.len() - 1]), None);
        assert_eq!(read_sign1(&[&message[..], &[0]].concat()), None);
        // The untagged structure, an attached payload, and a header that
        // names another algorithm.
        assert_eq!(read_sign1(&message[1..]), None);
        let mut attached = message.clone();
        attached[8] = 0x40;
        assert_eq!(read_sign1(&attached), None);
        let mut other = message;
        other[6] = 0x2f;
        assert_eq!(read_sign1(&other), None);
    }

    #[test]
    fn writes_a_payload_and_a_key_after_the_signature() {
        for len in [0, 23, 24, 255, 256, 0xffff, 0x10000] {
            let payload = vec![5; len];
            let record = SignedRecord::new(&payload, &SIGNATURE, &KEY).unwrap();
            let bytes = record.encode();
            assert_eq!(bytes.len(), SignedRecord::encoded_len(len));
            assert_eq!(SignedRecord::read(&bytes), Some(record), "{len}");
            let alone = sign1_with(&payload, &SIGNATURE);
            assert_eq!(alone.len(), sign1_with_len(len));
            assert_eq!(bytes[..alone.len()], alone);
            assert_eq!(
                read_sign1_with(&alone),
                Some((&payload[..], &SIGNATURE, &[][..]))
            );
        }
        assert_eq!(
            hi().encode()[..14],
            [
                0xd2, 0x84, 0x44, 0xa1, 0x01, 0x38, 0x30, 0xa0, 0x42, b'h', b'i', 0x59, 0x0c, 0xed
            ]
        );
        let bytes = evidence(&SIGNATURE, &KEY);
        assert_eq!(bytes.len(), EVIDENCE_BYTES);
        assert_eq!(bytes[SIGN1_BYTES..][..3], [0x59, 0x07, 0xa0]);
        assert_eq!(read_evidence(&bytes), Some((&SIGNATURE, &KEY)));
    }

    #[test]
    fn reads_only_the_shortest_form_of_a_length() {
        let tail = [&SIGNATURE_HEAD[..], &SIGNATURE, &KEY_HEAD, &KEY].concat();
        let open = [0xd2, 0x84, 0x44, 0xa1, 0x01, 0x38, 0x30, 0xa0];
        let read = |head: &[u8], payload: &[u8]| {
            SignedRecord::read(&[&open[..], head, payload, &tail].concat())
                .map(|record| record.statement.len())
        };
        assert_eq!(read(&[0x42], b"hi"), Some(2));
        assert_eq!(read(&[0x58, 2], b"hi"), None);
        assert_eq!(read(&[0x59, 0, 2], b"hi"), None);
        assert_eq!(read(&[0x5a, 0, 0, 0, 2], b"hi"), None);
        assert_eq!(read(&[0x5b, 0, 0, 0, 0, 0, 0, 0, 2], b"hi"), None);
        assert_eq!(read(&[0x58, 24], &[0; 24]), Some(24));
        assert_eq!(read(&[0x59, 0, 24], &[0; 24]), None);
        assert_eq!(read(&[0x59, 1, 0], &[0; 256]), Some(256));
        assert_eq!(read(&[0x5a, 0, 0, 1, 0], &[0; 256]), None);
        // An indefinite length, a text string, and a `nil` payload.
        assert_eq!(read(&[0x5f, 0x42], b"hi\xff"), None);
        assert_eq!(read(&[0x62], b"hi"), None);
        assert_eq!(read(&[0xf6], b""), None);
    }

    #[test]
    fn pairs_only_a_signature_and_a_key_of_their_lengths() {
        assert_eq!(SignedRecord::new(b"hi", &SIGNATURE, &KEY), Some(hi()));
        assert_eq!(SignedRecord::new(b"hi", &SIGNATURE[1..], &KEY), None);
        assert_eq!(SignedRecord::new(b"hi", &SIGNATURE, &KEY[1..]), None);
        assert_eq!(SignedRecord::new(b"hi", &KEY, &SIGNATURE), None);
    }

    #[test]
    fn gives_the_check_the_key_the_sig_structure_and_the_signature() {
        let record = hi();
        assert!(record.verify(|key, covered, signature| {
            key == &KEY && covered == to_be_signed(b"hi") && signature == &SIGNATURE
        }));
        assert!(!record.verify(|_, _, _| false));
        assert_eq!(record.to_be_signed(), to_be_signed(b"hi"));
    }

    #[test]
    fn reads_no_other_record() {
        let bytes = hi().encode();
        assert_eq!(SignedRecord::read(&bytes[..bytes.len() - 1]), None);
        assert_eq!(SignedRecord::read(&[&bytes[..], &[0]].concat()), None);
        // The key is a byte string of its own, so a record without its head
        // is refused, and so is one with no key.
        let at = sign1_with_len(2);
        assert_eq!(SignedRecord::read(&bytes[..at]), None);
        assert_eq!(
            SignedRecord::read(&[&bytes[..at], &bytes[at + 3..]].concat()),
            None
        );
        let mut header = bytes.clone();
        header[7] = 0xa1;
        assert_eq!(SignedRecord::read(&header), None);
        let evidence = evidence(&SIGNATURE, &KEY);
        assert_eq!(read_evidence(&evidence[..evidence.len() - 1]), None);
        assert_eq!(read_evidence(&[&evidence[..], &[0]].concat()), None);
        assert_eq!(read_evidence(&bytes), None);
    }

    #[test]
    fn writes_the_key_rfc_9964_defines() {
        let key = cose_key(&KEY);
        assert_eq!(
            key[..10],
            [0xa3, 0x01, 0x07, 0x03, 0x38, 0x30, 0x20, 0x59, 0x07, 0xa0]
        );
        assert_eq!(key[10..], KEY);
    }
}
