//! Bounded back references for large event rows. A tool's raw and shown
//! views often repeat the same bytes. Encode before enqueueing so the
//! writer and the WAL handle just one copy. Small and incompressible rows
//! keep their ordinary JSON representation.

/// Outside the JSON alphabet. The release index recognizes this prefix.
pub(super) const PREFIX: &[u8] = b"\0LZ";
const MAX: usize = u16::MAX as usize;

/// A literal is a zero distance followed by a length and bytes. A match
/// gives the distance back into the decoded row and the length to copy.
fn token(out: &mut Vec<u8>, distance: usize, len: usize) {
    out.extend_from_slice(&(distance as u16).to_le_bytes());
    out.extend_from_slice(&(len as u16).to_le_bytes());
}

pub(super) fn encode(bytes: Vec<u8>) -> Vec<u8> {
    if !(4096..=MAX).contains(&bytes.len()) {
        return bytes;
    }
    let mut out = PREFIX.to_vec();
    let mut last = [0u16; 4096];
    let mut start = 0;
    let mut i = 0;
    while i + 8 <= bytes.len() {
        let word = u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
        let slot = (word.wrapping_mul(2654435761) >> 20) as usize;
        let previous = last[slot] as usize;
        last[slot] = i as u16;
        if previous == i || bytes[previous..previous + 8] != bytes[i..i + 8] {
            i += 1;
            continue;
        }
        if start < i {
            token(&mut out, 0, i - start);
            out.extend_from_slice(&bytes[start..i]);
        }
        let mut len = 8;
        while i + len < bytes.len() && bytes[previous + len] == bytes[i + len] {
            len += 1;
        }
        token(&mut out, i - previous, len);
        i += len;
        start = i;
    }
    if start < bytes.len() {
        token(&mut out, 0, bytes.len() - start);
        out.extend_from_slice(&bytes[start..]);
    }
    if out.len() < bytes.len() { out } else { bytes }
}

/// Limit expansion even if a stored block was damaged.
pub(super) fn decode(mut input: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    while !input.is_empty() {
        let (&[a, b, c, d], rest) = input.split_first_chunk()?;
        input = rest;
        let distance = u16::from_le_bytes([a, b]) as usize;
        let len = u16::from_le_bytes([c, d]) as usize;
        if len == 0 || out.len() + len > MAX {
            return None;
        }
        if distance == 0 {
            let (literal, rest) = input.split_at_checked(len)?;
            out.extend_from_slice(literal);
            input = rest;
        } else {
            let start = out.len().checked_sub(distance)?;
            let mut left = len;
            while left > 0 {
                let n = left.min(out.len() - start);
                out.extend_from_within(start..start + n);
                left -= n;
            }
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn repeated_and_overlapping_views_round_trip_at_the_size_bound() {
        for bytes in [vec![b'a'; MAX], (0..MAX).map(|i| (i % 251) as u8).collect()] {
            let packed = encode(bytes.clone());
            assert_eq!(decode(packed.strip_prefix(PREFIX).unwrap()).unwrap(), bytes);
        }
        for input in [
            &[1, 0, 8, 0][..],
            &[0, 0, 2, 0, 1],
            &[0, 0, 1, 0, 1, 1, 0, 255, 255],
        ] {
            assert_eq!(decode(input), None);
        }
    }
}
