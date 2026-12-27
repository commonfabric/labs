//! Compresses the long texts of a message, each of them alone (CONN-27).

use std::io::Write;

use commonfabric_core_protocol::compressed::{encode, long_texts};
use flate2::{Compression, write::DeflateEncoder};

/// The most bytes that one stored DEFLATE block holds.
const STORED_BLOCK_BYTES: usize = u16::MAX as usize;

/// The final block of the stream, which is stored and empty.
const LAST_BLOCK: [u8; 5] = [1, 0, 0, 0xff, 0xff];

/// The largest message that is compressed on the thread that serves the socket.
const INLINE_BYTES: usize = 32 * 1024;

/// Returns the envelope of `message`, or `message` where that is not smaller.
/// Returns `None` only when the runtime stops before the work is done.
pub(super) async fn compress(message: Vec<u8>) -> Option<Vec<u8>> {
    if message.len() <= INLINE_BYTES {
        return Some(envelope(message));
    }
    tokio::task::spawn_blocking(move || envelope(message))
        .await
        .ok()
}

fn envelope(message: Vec<u8>) -> Vec<u8> {
    let Some(stream) = stream(&message) else {
        return message;
    };
    match encode(message.len(), &stream) {
        Ok(bytes) if bytes.len() < message.len() => bytes,
        _ => message,
    }
}

/// Returns a DEFLATE stream of `message`, or `None` where it has no long text.
///
/// The compressor starts afresh for each text, and whether a text is stored
/// as it is depends on that text alone. The bytes between the texts are
/// always stored. So the size of the stream is a sum with one term for each
/// text, and no term depends on another text.
fn stream(message: &[u8]) -> Option<Vec<u8>> {
    let texts = long_texts(message);
    if texts.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(message.len() / 2);
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    let mut end = 0;
    for range in texts {
        store(&mut out, message.get(end..range.start)?);
        end = range.end;
        let text = &message[range];
        encoder.write_all(text).ok()?;
        // Ends the block on a whole byte.
        encoder.flush().ok()?;
        let block = std::mem::take(encoder.get_mut());
        encoder.reset(Vec::new()).ok()?;
        if block.len() < text.len() {
            out.extend(block);
        } else {
            store(&mut out, text);
        }
    }
    store(&mut out, &message[end..]);
    out.extend(LAST_BLOCK);
    Some(out)
}

fn store(out: &mut Vec<u8>, bytes: &[u8]) {
    for block in bytes.chunks(STORED_BLOCK_BYTES) {
        let len = block.len() as u16;
        out.push(0);
        out.extend(len.to_le_bytes());
        out.extend((!len).to_le_bytes());
        out.extend(block);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_protocol::{compressed::decode, wire::Writer};
    use flate2::read::DeflateDecoder;
    use std::io::Read;

    fn blob(w: &mut Writer, body: Writer) {
        let body = body.finish();
        w.len(body.len()).unwrap();
        w.bytes(&body).unwrap();
    }

    /// A `frame` with a delta that adds one row for each text.
    fn frame(texts: &[&str]) -> Vec<u8> {
        let mut delta = Writer::payload();
        delta.len(texts.len()).unwrap();
        for text in texts {
            delta.bytes(&[0; 1 + 48 + 2]).unwrap();
            delta.u32(1).unwrap();
            delta.bytes(&[0; 8]).unwrap();
            delta.bytes(&[1, 4]).unwrap();
            let units: Vec<_> = text.encode_utf16().collect();
            delta.len(units.len()).unwrap();
            for unit in units {
                delta.bytes(&unit.to_le_bytes()).unwrap();
            }
        }
        let mut w = Writer::message(5);
        w.bytes(&[0; 8 + 12]).unwrap();
        w.u32(1).unwrap();
        w.bytes(&[0; 8 + 9]).unwrap();
        blob(&mut w, delta);
        w.u32(0).unwrap();
        w.finish_message().unwrap()
    }

    fn restore(envelope: &[u8]) -> Vec<u8> {
        let (size, stream) = decode(envelope).expect("an envelope");
        let mut message = Vec::new();
        DeflateDecoder::new(stream)
            .read_to_end(&mut message)
            .unwrap();
        assert_eq!(message.len(), size);
        message
    }

    fn prose(seed: u64, units: usize) -> String {
        let mut state = seed;
        let mut out = String::new();
        while out.len() < units {
            state = state
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            out.push_str(
                ["common ", "fabric ", "topic ", "row ", "é label "][(state >> 40) as usize % 5],
            );
        }
        out.chars().take(units).collect()
    }

    /// Text that DEFLATE cannot make smaller.
    fn noise(units: usize) -> String {
        let mut state = 1u64;
        (0..units)
            .map(|_| {
                state = state
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                char::from_u32(0x1000 + (state >> 40) as u32 % 0xc000).unwrap_or('x')
            })
            .collect()
    }

    #[tokio::test]
    async fn a_client_restores_the_message() {
        let (long, noise) = (prose(1, 90_000), noise(40_000));
        for texts in [
            &[long.as_str()][..],
            &[&prose(2, 700), "short", &noise, &long],
        ] {
            let message = frame(texts);
            let bytes = compress(message.clone()).await.unwrap();
            assert!(bytes.len() < message.len());
            assert_eq!(restore(&bytes), message);
        }
    }

    #[tokio::test]
    async fn a_message_that_would_not_shrink_is_sent_as_it_is() {
        for text in ["short", &noise(300)] {
            let message = frame(&[text]);
            assert_eq!(compress(message.clone()).await.unwrap(), message);
        }
    }

    #[test]
    fn the_size_shows_nothing_about_what_two_texts_have_in_common() {
        let size = |texts: &[&str]| stream(&frame(texts)).unwrap().len();
        let texts = [prose(1, 600), prose(2, 600), noise(600)];
        let empty = size(&[&texts[0]]);
        for guess in &texts {
            for private in &texts {
                // Each text adds the same bytes whatever the other text is.
                let alone = |text: &str| size(&[text]) as i64 - empty as i64;
                let pair = size(&[guess, private]) as i64;
                let base = size(&[&texts[0], &texts[0]]) as i64;
                assert_eq!(pair - base, alone(guess) + alone(private));
            }
        }
        // The guess and the private text are equal here, and a compressor that
        // kept its state would make the second one almost free.
        assert!(size(&[&texts[0], &texts[0]]) as i64 > 2 * empty as i64 - 200);
    }
}
