//! A server message whose long texts are compressed, each of them alone.
//!
//! Somebody who watches the network sees the size of a message. If a text could
//! refer to another one, that size would show what the two have in common, and
//! one writer could use it to guess the text of another.

use std::ops::Range;

use crate::{
    Result,
    resolve::Walk,
    wire::{Reader, Writer},
};

/// The kind of the envelope. It holds the size of the message inside and a
/// DEFLATE stream of its bytes (CONN-27).
pub const COMPRESSED: u8 = 46;

/// A client that lists this feature can receive the envelope.
pub const FEATURE: &str = "compressed";

/// The shortest text, in bytes, that is worth a DEFLATE block of its own.
pub const LONG_TEXT_BYTES: usize = 512;

/// Encodes the envelope of a message of `size` bytes.
pub fn encode(size: usize, stream: &[u8]) -> Result<Vec<u8>> {
    let mut w = Writer::message(COMPRESSED);
    w.len(size)?;
    w.len(stream.len())?;
    w.bytes(stream)?;
    w.finish_message()
}

/// Returns the size of the message inside an envelope, and its stream.
pub fn decode(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let (kind, mut r) = Reader::message(bytes).ok()?;
    if kind != COMPRESSED {
        return None;
    }
    let size = r.u32().ok()? as usize;
    let stream = blob(&mut r).ok()?;
    r.finish_message().ok()?;
    (size <= crate::MAX_FRAME_BYTES).then_some((size, stream))
}

/// Returns where the long texts of a `first` or a `frame` are, in order. Each
/// range is one stored value. Returns none for another kind of message, and
/// for one that does not decode.
pub fn long_texts(message: &[u8]) -> Vec<Range<usize>> {
    texts(message).unwrap_or_default()
}

fn blob<'a>(r: &mut Reader<'a>) -> Result<&'a [u8]> {
    let len = r.u32()? as usize;
    r.take(len)
}

fn positions(r: &mut Reader<'_>) -> Result<()> {
    r.u64()?;
    if r.byte()? != 0 {
        r.u64()?;
    }
    Ok(())
}

fn texts(message: &[u8]) -> Result<Vec<Range<usize>>> {
    let (kind, mut r) = Reader::message(message)?;
    let mut walk = Walk::default();
    match kind {
        4 => {
            r.take(16)?;
            positions(&mut r)?;
            for _ in 0..3 {
                blob(&mut r)?;
            }
            for _ in 0..2 {
                walk.table(blob(&mut r)?, false)?;
            }
        }
        5 => {
            r.u64()?;
            for _ in 0..3 {
                blob(&mut r)?;
            }
            for _ in 0..r.count(65_536, 21)? {
                r.take(8)?;
                positions(&mut r)?;
                walk.table(blob(&mut r)?, true)?;
            }
        }
        _ => {}
    }
    let start = message.as_ptr() as usize;
    Ok(walk
        .long_texts
        .iter()
        .map(|text| {
            let at = text.as_ptr() as usize - start;
            at..at + text.len()
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(w: &mut Writer, units: usize) {
        w.byte(4).unwrap();
        w.len(units).unwrap();
        w.bytes(&vec![7; 2 * units]).unwrap();
    }

    fn row(w: &mut Writer, units: &[usize]) {
        w.bytes(&[0; 48]).unwrap();
        w.bytes(&[0; 2]).unwrap();
        w.len(units.len()).unwrap();
        for &units in units {
            w.bytes(&[0; 8]).unwrap();
            w.byte(1).unwrap();
            text(w, units);
        }
    }

    fn blob_of(w: &mut Writer, body: Writer) {
        let body = body.finish();
        w.len(body.len()).unwrap();
        w.bytes(&body).unwrap();
    }

    /// One change of a view: a reason, an update with a text, and a placement.
    fn views(units: usize) -> Writer {
        let mut w = Writer::payload();
        w.u32(1).unwrap();
        w.bytes(&[0; 8]).unwrap();
        w.u32(3).unwrap();
        w.bytes(&[5, 1, 2]).unwrap();
        w.byte(2).unwrap();
        w.bytes(&[0; 33]).unwrap();
        w.u32(1).unwrap();
        w.u32(0).unwrap();
        w.bytes(&[1, 0, 1]).unwrap();
        text(&mut w, units);
        w.bytes(&[0; 8]).unwrap();
        w.byte(1).unwrap();
        w.bytes(&[0; 36]).unwrap();
        w
    }

    fn first() -> Vec<u8> {
        let mut w = Writer::message(4);
        w.bytes(&[0; 16 + 9]).unwrap();
        w.bytes(&[0; 12]).unwrap();
        let mut rows = Writer::payload();
        rows.u32(1).unwrap();
        row(&mut rows, &[300, 255, 256]);
        rows.bytes(&views(400).finish()).unwrap();
        blob_of(&mut w, rows);
        let mut support = Writer::payload();
        support.u32(1).unwrap();
        row(&mut support, &[500]);
        blob_of(&mut w, support);
        w.byte(0).unwrap();
        w.finish_message().unwrap()
    }

    fn frame() -> Vec<u8> {
        let mut w = Writer::message(5);
        w.bytes(&[0; 8 + 12]).unwrap();
        w.u32(1).unwrap();
        w.bytes(&[0; 8 + 9]).unwrap();
        let mut delta = Writer::payload();
        delta.u32(2).unwrap();
        delta.byte(0).unwrap();
        row(&mut delta, &[300]);
        delta.byte(3).unwrap();
        delta.bytes(&views(400).finish()).unwrap();
        blob_of(&mut w, delta);
        w.u32(0).unwrap();
        w.finish_message().unwrap()
    }

    #[test]
    fn long_texts_are_found_in_rows_views_and_changes() {
        for (message, units) in [
            (first(), &[300, 256, 400, 500][..]),
            (frame(), &[300, 400][..]),
        ] {
            let found = long_texts(&message);
            assert_eq!(found.iter().map(|r| r.len() / 2).collect::<Vec<_>>(), units);
            for range in found {
                assert!(message[range].iter().all(|&byte| byte == 7));
            }
        }
    }

    #[test]
    fn a_message_that_does_not_decode_has_no_long_texts() {
        let mut message = frame();
        message[5] = 9;
        assert!(long_texts(&message).is_empty());
        assert!(long_texts(&message[..message.len() - 1]).is_empty());
        assert!(long_texts(&[]).is_empty());
    }

    #[test]
    fn an_envelope_states_the_size_of_the_message_inside() {
        let bytes = encode(9, b"stream").unwrap();
        assert_eq!(decode(&bytes), Some((9, &b"stream"[..])));
        assert_eq!(decode(&frame()), None);
        assert_eq!(
            decode(&encode(crate::MAX_FRAME_BYTES + 1, b"").unwrap()),
            None
        );
    }
}
