//! Files named by the digest of their content (AGENT-48).

use std::{
    fs::{self, File},
    io::Write,
    path::Path,
};

use harness_records::Digest;
use sha2::{Digest as _, Sha256};

/// The SHA-256 digest of `bytes`, as its 32 bytes.
pub fn digest_bytes(bytes: &[u8]) -> [u8; 32] {
    Sha256::digest(bytes).into()
}

/// The digest of `bytes`: SHA-256, in lowercase hexadecimal.
pub fn digest(bytes: &[u8]) -> Digest {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut text = String::with_capacity(64);
    for byte in digest_bytes(bytes) {
        text.push(DIGITS[usize::from(byte >> 4)] as char);
        text.push(DIGITS[usize::from(byte & 0xf)] as char);
    }
    Digest::new(text).expect("64 hexadecimal digits are a digest")
}

/// Writes `bytes` as `directory/name` and returns when the file is on stable
/// media, where `sync` asks for that. The file appears under its name only
/// when it is complete, and a file that exists is left as it is (AH-ART-2,
/// AH-OBS-1).
pub(crate) fn write(directory: &Path, name: &str, bytes: &[u8], sync: bool) -> std::io::Result<()> {
    let path = directory.join(name);
    if path.exists() {
        return Ok(());
    }
    fs::create_dir_all(directory)?;
    // One thread writes files, so the name of the unfinished file is free.
    let unfinished = directory.join(format!(".{name}.unfinished"));
    let mut file = File::create(&unfinished)?;
    file.write_all(bytes)?;
    if sync {
        file.sync_all()?;
    }
    drop(file);
    fs::rename(&unfinished, &path)?;
    if sync {
        File::open(directory)?.sync_all()?;
    }
    Ok(())
}
