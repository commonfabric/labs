//! Validates the bounded WAL before SQLite can discard its tail on recovery.

use std::{
    fs::OpenOptions,
    io::{self, BufReader, Read, Seek},
    path::Path,
};

use crate::binding::{Error, Result, WAL_PAGE_BOUND};

use super::lock::sidecar;

const HEADER: usize = 32;
const FRAME_HEADER: usize = 24;
const VERSION: u32 = 3_007_000;

/// Verifies each complete frame in checksum order and returns bytes read.
pub(crate) fn validate(path: &Path) -> Result<u64> {
    let file = match OpenOptions::new()
        .read(true)
        .write(true)
        .open(sidecar(path, "-wal"))
    {
        Ok(file) => file,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(0),
        Err(error) => return Err(error.into()),
    };
    let len = file.metadata()?.len();
    if len < HEADER as u64 {
        if len != 0 {
            file.set_len(0)?;
        }
        return Ok(0);
    }
    let mut file = BufReader::new(file);
    let mut header = [0; HEADER];
    file.read_exact(&mut header)?;
    let error = |offset| Error::WalCorrupt { offset };
    let mut checksum = Checksum {
        big_endian: match be(&header[..4]) {
            0x377f_0682 => false,
            0x377f_0683 => true,
            _ => return Err(error(0)),
        },
        words: [0; 2],
    };
    checksum.add(&header[..24]);
    let page_size = be(&header[8..12]) as usize;
    if be(&header[4..8]) != VERSION
        || !(512..=65_536).contains(&page_size)
        || !page_size.is_power_of_two()
        || !checksum.matches(&header[24..])
    {
        return Err(error(0));
    }

    let mut frame = vec![0; FRAME_HEADER + page_size];
    let frame_size = frame.len() as u64;
    let frames = (len - HEADER as u64) / frame_size;
    if frames > WAL_PAGE_BOUND {
        return Err(error(HEADER as u64 + WAL_PAGE_BOUND * frame_size));
    }
    let mut committed_end = HEADER as u64;
    for item in 0..frames {
        let offset = HEADER as u64 + item * frame_size;
        file.read_exact(&mut frame)?;
        // The VFS removes old frames before publishing a new WAL header.
        // The frame checksum excludes its salts, so a mismatch is ambiguous
        // even when the checksum is valid.
        if frame[8..16] != header[16..24] || be(&frame[..4]) == 0 {
            return Err(error(offset));
        }
        checksum.add(&frame[..8]);
        checksum.add(&frame[FRAME_HEADER..]);
        if !checksum.matches(&frame[16..24]) {
            return Err(error(offset));
        }
        if be(&frame[4..8]) != 0 {
            committed_end = offset + frame_size;
        }
    }
    // Remove the ignored bytes before a later crash can leave a new frame
    // header above an old payload at the same physical offset.
    let bytes_read = file.get_mut().stream_position()?;
    if committed_end < len {
        file.get_ref().set_len(committed_end)?;
    }
    Ok(bytes_read)
}

struct Checksum {
    big_endian: bool,
    words: [u32; 2],
}

impl Checksum {
    fn add(&mut self, bytes: &[u8]) {
        let (pairs, remainder) = bytes.as_chunks::<8>();
        assert!(remainder.is_empty());
        let word = |bytes: &[u8]| {
            let bytes = bytes.try_into().expect("checksum word");
            if self.big_endian {
                u32::from_be_bytes(bytes)
            } else {
                u32::from_le_bytes(bytes)
            }
        };
        let [mut a, mut b] = self.words;
        for pair in pairs {
            a = a.wrapping_add(word(&pair[..4])).wrapping_add(b);
            b = b.wrapping_add(word(&pair[4..])).wrapping_add(a);
        }
        self.words = [a, b];
    }

    fn matches(&self, stored: &[u8]) -> bool {
        self.words == [be(&stored[..4]), be(&stored[4..])]
    }
}

fn be(bytes: &[u8]) -> u32 {
    u32::from_be_bytes(bytes.try_into().expect("WAL word"))
}
