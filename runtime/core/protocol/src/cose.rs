//! The `COSE_Sign1` (RFC 9052) that proves an `open`. Its shape never
//! varies, so these functions write and read its bytes directly and no
//! general CBOR codec is involved.
//!
//! The protected header holds the algorithm alone, ML-DSA-65 (RFC 9964). The
//! payload is detached: both sides build it from the challenge. The
//! signature covers `Sig_structure`, under the empty ML-DSA context that
//! RFC 9964 requires.

/// Size of an ML-DSA-65 signature.
const SIGNATURE_BYTES: usize = 3309;

/// `{1: -49}`, the algorithm ML-DSA-65, as a byte string.
const PROTECTED: [u8; 5] = [0x44, 0xa1, 0x01, 0x38, 0x30];

/// Tag 18 and an array of four items.
const SIGN1_HEAD: [u8; 2] = [0xd2, 0x84];

/// An empty unprotected header, a `nil` payload, and the head of a byte
/// string of [`SIGNATURE_BYTES`].
const DETACHED: [u8; 5] = [0xa0, 0xf6, 0x59, 0x0c, 0xed];

/// Size of the whole structure.
pub const SIGN1_BYTES: usize =
    SIGN1_HEAD.len() + PROTECTED.len() + DETACHED.len() + SIGNATURE_BYTES;

/// Returns the `Sig_structure` of a `COSE_Sign1` with no external data,
/// which is what the signature covers.
pub fn to_be_signed(payload: &[u8]) -> Vec<u8> {
    let mut out = vec![0x84, 0x6a];
    out.extend(b"Signature1");
    out.extend(PROTECTED);
    out.push(0x40);
    // The head of a byte string, in its shortest form.
    match payload.len() {
        len @ 0..=23 => out.push(0x40 | len as u8),
        len @ 24..=0xff => out.extend([0x58, len as u8]),
        len @ 0x100..=0xffff => {
            out.push(0x59);
            out.extend((len as u16).to_be_bytes());
        }
        len => {
            out.push(0x5a);
            out.extend((len as u32).to_be_bytes());
        }
    }
    out.extend(payload);
    out
}

/// Writes the tagged `COSE_Sign1` with a detached payload.
pub fn sign1(signature: &[u8; SIGNATURE_BYTES]) -> Vec<u8> {
    [&SIGN1_HEAD[..], &PROTECTED, &DETACHED, signature].concat()
}

/// Returns the signature of exactly what [`sign1`] writes, and of nothing
/// else.
pub fn read_sign1(bytes: &[u8]) -> Option<&[u8; SIGNATURE_BYTES]> {
    bytes
        .strip_prefix(&SIGN1_HEAD)?
        .strip_prefix(&PROTECTED)?
        .strip_prefix(&DETACHED)?
        .try_into()
        .ok()
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let message = sign1(&[7; SIGNATURE_BYTES]);
        assert_eq!(message.len(), SIGN1_BYTES);
        assert_eq!(
            message[..12],
            [
                0xd2, 0x84, 0x44, 0xa1, 0x01, 0x38, 0x30, 0xa0, 0xf6, 0x59, 0x0c, 0xed
            ]
        );
        assert_eq!(read_sign1(&message), Some(&[7; SIGNATURE_BYTES]));
    }

    #[test]
    fn reads_no_other_encoding() {
        let message = sign1(&[7; SIGNATURE_BYTES]);
        assert!(read_sign1(&message[..message.len() - 1]).is_none());
        assert!(read_sign1(&[&message[..], &[0]].concat()).is_none());
        // Untagged, another algorithm, a key identifier in the unprotected
        // header, a present payload, a longer head.
        assert!(read_sign1(&message[1..]).is_none());
        for (index, byte) in [(6, 0x2f), (7, 0xa1), (8, 0x40), (9, 0x5a)] {
            let mut other = message.clone();
            other[index] = byte;
            assert!(read_sign1(&other).is_none(), "{index}");
        }
    }
}
