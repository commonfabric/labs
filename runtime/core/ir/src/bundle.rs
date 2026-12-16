//! PLAN-92 identifies a bundle by the SHA-256 of its manifest. The format-6
//! MessagePack tuple holds a map of UTF-8 paths to binary SHA-256 digests in
//! byte order, the entry path, and a binary lock digest or nil. All lengths
//! use the shortest representation.
//!
//! The self-contained CFSB frame carries that manifest followed by the module
//! texts in map order and the lock when present. Each payload has an unsigned
//! LEB128 byte length. A final 0 or 1 marks an optional 32-byte debug hash.
//! Debug information belongs to a plan and leaves bundle identity unchanged.

use std::{collections::BTreeMap, error::Error, fmt};

use sha2::{Digest, Sha256};

use crate::integer;

const MAGIC: &[u8] = b"CFSB\x02";
const MAX_FRAME: usize = 16 * 1024 * 1024;
const MAX_MODULES: usize = 4096;
const MAX_PATH: usize = 1024;

type Hash = [u8; 32];
type Result<T> = std::result::Result<T, BundleError>;

/// SHA-256 of the canonical manifest bytes.
#[derive(Clone, Copy, Debug, Eq, Hash, Ord, PartialEq, PartialOrd)]
pub struct BundleHash(pub [u8; 32]);

/// A rejected bundle, manifest or source file.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum BundleError {
    InvalidEncoding,
    InvalidPath,
    InvalidText,
    MissingEntry,
    UnorderedPath,
    LimitExceeded,
    HashMismatch,
    TrailingBytes,
}

impl fmt::Display for BundleError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Invalid source bundle ({self:?})")
    }
}

impl Error for BundleError {}

/// Computes a blob address over the exact bytes supplied.
pub fn content_hash(bytes: &[u8]) -> Hash {
    Sha256::digest(bytes).into()
}

/// Checks a bundle-relative module specifier without filesystem normalization.
pub fn valid_path(path: &str) -> bool {
    path.len() <= MAX_PATH
        && !path.contains(['\0', '\\', ':', '?', '#'])
        && path.split('/').all(|p| !matches!(p, "" | "." | ".."))
}

/// Keeps binary assets in the compiler's string map. Only non-module files
/// use this reversible escape. Wire frames and the store carry the raw bytes.
pub fn source_text(path: &str, bytes: &[u8]) -> Result<String> {
    let text = str::from_utf8(bytes);
    if path.ends_with(".ts") || path.ends_with(".tsx") {
        return text
            .map(str::to_owned)
            .map_err(|_| BundleError::InvalidText);
    }
    if let Ok(s) = text
        && !s.starts_with('\0')
    {
        return Ok(s.to_owned());
    }
    Ok(std::iter::once('\0')
        .chain(bytes.iter().copied().map(char::from))
        .collect())
}

/// Recovers the exact bytes used to compute a file's digest.
pub fn source_bytes(path: &str, text: &str) -> Result<Vec<u8>> {
    if !path.ends_with(".ts")
        && !path.ends_with(".tsx")
        && let Some(payload) = text.strip_prefix('\0')
    {
        let bytes = payload
            .chars()
            .map(|c| u8::try_from(c).map_err(|_| BundleError::InvalidText))
            .collect::<Result<Vec<_>>>()?;
        if str::from_utf8(&bytes).is_ok_and(|s| !s.starts_with('\0')) {
            return Err(BundleError::InvalidEncoding);
        }
        return Ok(bytes);
    }
    Ok(text.as_bytes().to_vec())
}

pub fn file_bytes((path, text): (String, String)) -> Result<(String, Vec<u8>)> {
    let bytes = source_bytes(&path, &text)?;
    Ok((path, bytes))
}

/// The content addresses shared by every plan from the same compile.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceManifest {
    pub modules: BTreeMap<String, Hash>,
    pub entry: String,
    pub lock_hash: Option<Hash>,
}

/// Source bytes for one compile, with an optional plan debug reference.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct SourceBundle {
    pub entry: String,
    pub modules: BTreeMap<String, String>,
    pub lock: Option<Vec<u8>>,
    pub debug_hash: Option<Hash>,
}

fn check_paths<T>(entry: &str, modules: &BTreeMap<String, T>) -> Result<()> {
    if modules.len() > MAX_MODULES {
        return Err(BundleError::LimitExceeded);
    }
    if !modules.contains_key(entry) {
        return Err(BundleError::MissingEntry);
    }
    if !modules.keys().all(|path| valid_path(path)) {
        return Err(BundleError::InvalidPath);
    }
    Ok(())
}

impl SourceManifest {
    pub fn from_sources(
        entry: &str,
        sources: &BTreeMap<String, String>,
        lock: Option<&[u8]>,
    ) -> Result<Self> {
        let files = sources
            .iter()
            .map(|(k, v)| Ok((k.clone(), source_bytes(k, v)?)))
            .collect::<Result<BTreeMap<_, _>>>()?;
        Self::from_files(entry, &files, lock)
    }

    /// Hashes borrowed UTF-8 sources and an optional binary lock byte for byte.
    pub fn from_files(
        entry: &str,
        modules: &BTreeMap<String, impl AsRef<[u8]>>,
        lock: Option<&[u8]>,
    ) -> Result<Self> {
        check_paths(entry, modules)?;
        let mut hashes = BTreeMap::new();
        for (path, source) in modules {
            let bytes = source.as_ref();
            if path == entry || path.ends_with(".ts") || path.ends_with(".tsx") {
                str::from_utf8(bytes).map_err(|_| BundleError::InvalidText)?;
            }
            hashes.insert(path.clone(), content_hash(bytes));
        }
        Ok(Self {
            modules: hashes,
            entry: entry.to_owned(),
            lock_hash: lock.map(content_hash),
        })
    }

    /// Encodes the exact tuple stored under the bundle's identity.
    pub fn encode(&self) -> Result<Vec<u8>> {
        check_paths(&self.entry, &self.modules)?;
        let mut bytes = vec![0x93];
        let count = self.modules.len();
        if count < 16 {
            bytes.push(0x80 | count as u8);
        } else {
            bytes.push(0xde);
            bytes.extend_from_slice(&(count as u16).to_be_bytes());
        }
        for (path, hash) in &self.modules {
            write_path(&mut bytes, path);
            write_hash(&mut bytes, hash);
        }
        write_path(&mut bytes, &self.entry);
        if let Some(hash) = &self.lock_hash {
            write_hash(&mut bytes, hash);
        } else {
            bytes.push(0xc0);
        }
        Ok(bytes)
    }

    /// Reads one canonical tuple and rejects any suffix.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes)?;
        let manifest = reader.manifest()?;
        reader.finish()?;
        Ok(manifest)
    }

    /// Returns the canonical bytes and their address for content storage.
    pub fn encode_hashed(&self) -> Result<(Vec<u8>, BundleHash)> {
        let bytes = self.encode()?;
        let hash = BundleHash(content_hash(&bytes));
        Ok((bytes, hash))
    }

    /// Computes the PLAN-92 identity.
    pub fn hash(&self) -> Result<BundleHash> {
        Ok(self.encode_hashed()?.1)
    }
}

impl SourceBundle {
    /// Derives the manifest from the unmodified module and lock bytes.
    pub fn manifest(&self) -> Result<SourceManifest> {
        SourceManifest::from_sources(&self.entry, &self.modules, self.lock.as_deref())
    }

    /// Computes the same identity as a store holding the files separately.
    pub fn hash(&self) -> Result<BundleHash> {
        self.manifest()?.hash()
    }

    /// Encodes the manifest and its files in a single bounded frame.
    pub fn encode(&self) -> Result<Vec<u8>> {
        let mut bytes = MAGIC.to_vec();
        bytes.extend_from_slice(&self.manifest()?.encode()?);
        for (path, source) in &self.modules {
            write_payload(&mut bytes, &source_bytes(path, source)?)?;
        }
        if let Some(lock) = &self.lock {
            write_payload(&mut bytes, lock)?;
        }
        bytes.push(u8::from(self.debug_hash.is_some()));
        if let Some(hash) = self.debug_hash {
            bytes.extend_from_slice(&hash);
        }
        if bytes.len() > MAX_FRAME {
            return Err(BundleError::LimitExceeded);
        }
        Ok(bytes)
    }

    /// Verifies each file against its declared digest before returning the bundle.
    pub fn decode(bytes: &[u8]) -> Result<Self> {
        let mut reader = Reader::new(bytes)?;
        reader.expect(MAGIC)?;
        let manifest = reader.manifest()?;
        let mut modules = BTreeMap::new();
        for (path, hash) in manifest.modules {
            let bytes = reader.payload(hash)?;
            if path == manifest.entry {
                str::from_utf8(bytes).map_err(|_| BundleError::InvalidText)?;
            }
            let text = source_text(&path, bytes)?;
            modules.insert(path, text);
        }
        let lock = manifest
            .lock_hash
            .map(|hash| reader.payload(hash).map(<[u8]>::to_vec))
            .transpose()?;
        let debug_hash = match reader.byte()? {
            0 => None,
            1 => Some(reader.array()?),
            _ => return Err(BundleError::InvalidEncoding),
        };
        reader.finish()?;
        Ok(Self {
            entry: manifest.entry,
            modules,
            lock,
            debug_hash,
        })
    }
}

fn write_path(bytes: &mut Vec<u8>, path: &str) {
    match path.len() {
        n @ 0..=31 => bytes.push(0xa0 | n as u8),
        n @ 32..=255 => bytes.extend_from_slice(&[0xd9, n as u8]),
        n => {
            bytes.push(0xda);
            bytes.extend_from_slice(&(n as u16).to_be_bytes());
        }
    }
    bytes.extend_from_slice(path.as_bytes());
}

fn write_hash(bytes: &mut Vec<u8>, hash: &Hash) {
    bytes.extend_from_slice(&[0xc4, 32]);
    bytes.extend_from_slice(hash);
}

fn write_payload(bytes: &mut Vec<u8>, payload: &[u8]) -> Result<()> {
    integer::write_unsigned(payload.len() as u64, |byte| {
        bytes.push(byte);
        Ok(())
    })?;
    if payload.len() > MAX_FRAME.saturating_sub(bytes.len()) {
        return Err(BundleError::LimitExceeded);
    }
    bytes.extend_from_slice(payload);
    Ok(())
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn new(bytes: &'a [u8]) -> Result<Self> {
        if bytes.len() > MAX_FRAME {
            return Err(BundleError::LimitExceeded);
        }
        Ok(Self(bytes))
    }

    fn take(&mut self, len: usize) -> Result<&'a [u8]> {
        self.0.split_off(..len).ok_or(BundleError::InvalidEncoding)
    }

    fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        self.take(N)?
            .try_into()
            .map_err(|_| BundleError::InvalidEncoding)
    }

    fn byte(&mut self) -> Result<u8> {
        Ok(self.array::<1>()?[0])
    }

    fn expect(&mut self, prefix: &[u8]) -> Result<()> {
        self.0 = self
            .0
            .strip_prefix(prefix)
            .ok_or(BundleError::InvalidEncoding)?;
        Ok(())
    }

    fn finish(self) -> Result<()> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(BundleError::TrailingBytes)
        }
    }

    fn path(&mut self) -> Result<String> {
        let len = match self.byte()? {
            tag @ 0xa0..=0xbf => usize::from(tag & 31),
            0xd9 => usize::from(self.byte()?),
            0xda => usize::from(u16::from_be_bytes(self.array()?)),
            _ => return Err(BundleError::InvalidEncoding),
        };
        let path = str::from_utf8(self.take(len)?).map_err(|_| BundleError::InvalidText)?;
        if !valid_path(path) {
            return Err(BundleError::InvalidPath);
        }
        Ok(path.to_owned())
    }

    fn hash(&mut self) -> Result<Hash> {
        self.expect(&[0xc4, 32])?;
        self.array()
    }

    fn manifest(&mut self) -> Result<SourceManifest> {
        let start = self.0;
        self.expect(&[0x93])?;
        let count = match self.byte()? {
            tag @ 0x80..=0x8f => usize::from(tag & 15),
            0xde => usize::from(u16::from_be_bytes(self.array()?)),
            _ => return Err(BundleError::InvalidEncoding),
        };
        if count > MAX_MODULES {
            return Err(BundleError::LimitExceeded);
        }
        let mut modules = BTreeMap::new();
        for _ in 0..count {
            let path = self.path()?;
            if modules
                .last_key_value()
                .is_some_and(|(last, _)| last >= &path)
            {
                return Err(BundleError::UnorderedPath);
            }
            modules.insert(path, self.hash()?);
        }
        let entry = self.path()?;
        let lock_hash = if self.0.starts_with(&[0xc0]) {
            self.byte()?;
            None
        } else {
            Some(self.hash()?)
        };
        let manifest = SourceManifest {
            modules,
            entry,
            lock_hash,
        };
        // The encoder selects the shortest map and string widths.
        if manifest.encode()? != start[..start.len() - self.0.len()] {
            return Err(BundleError::InvalidEncoding);
        }
        Ok(manifest)
    }

    fn payload(&mut self, hash: Hash) -> Result<&'a [u8]> {
        let len = integer::read_unsigned(|| self.byte(), BundleError::InvalidEncoding)?;
        let bytes = self.take(usize::try_from(len).map_err(|_| BundleError::LimitExceeded)?)?;
        if content_hash(bytes) != hash {
            return Err(BundleError::HashMismatch);
        }
        Ok(bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bundle() -> SourceBundle {
        SourceBundle {
            entry: "b".into(),
            modules: BTreeMap::from([("b".into(), "B".into()), ("a".into(), "\r\n".into())]),
            lock: Some(vec![0xff]),
            debug_hash: None,
        }
    }

    #[test]
    fn identity_is_the_manifest_digest_and_excludes_plan_debug() {
        let mut source = bundle();
        let manifest = source.manifest().unwrap();
        let (bytes, hash) = manifest.encode_hashed().unwrap();
        assert_eq!(
            hash,
            BundleHash([
                0x92, 0xc1, 0xf4, 0xb1, 0xdf, 0x61, 0xe3, 0xbd, 0x64, 0x61, 0x6d, 0x52, 0xd6, 0x3a,
                0x38, 0x3b, 0x6a, 0x84, 0xc3, 0xda, 0x91, 0x7d, 0xee, 0x19, 0x91, 0xe5, 0x2d, 0x86,
                0xc3, 0x91, 0x00, 0xcc,
            ])
        );
        assert_eq!(SourceManifest::decode(&bytes).unwrap(), manifest);
        assert_eq!(source.hash().unwrap(), hash);
        let frame = [b"CFSB\x02".as_slice(), &bytes, b"\x02\r\n\x01B\x01\xff\x00"].concat();
        assert_eq!(source.encode().unwrap(), frame);
        assert_eq!(SourceBundle::decode(&frame).unwrap(), source);
        source.debug_hash = Some([9; 32]);
        assert_eq!(source.hash().unwrap(), hash);
        assert_eq!(
            SourceBundle::decode(&source.encode().unwrap()).unwrap(),
            source
        );
        source.modules.insert("a".into(), "\n".into());
        assert_ne!(source.hash().unwrap(), hash);
    }

    #[test]
    fn absent_empty_and_binary_locks_have_distinct_identities() {
        let mut source = bundle();
        let mut hashes = std::collections::BTreeSet::new();
        for lock in [None, Some(vec![]), Some(vec![0xff])] {
            source.lock = lock;
            assert!(hashes.insert(source.hash().unwrap()));
            assert_eq!(
                SourceBundle::decode(&source.encode().unwrap()).unwrap(),
                source
            );
        }
    }

    #[test]
    fn rejects_duplicate_and_decreasing_paths_before_collecting_the_map() {
        let bytes = bundle().manifest().unwrap().encode().unwrap();
        // Both one-byte paths have a 2-byte string and a 34-byte binary digest.
        for paths in [b"bb", b"ba"] {
            let mut bad = bytes.clone();
            bad[3] = paths[0];
            bad[39] = paths[1];
            assert_eq!(
                SourceManifest::decode(&bad),
                Err(BundleError::UnorderedPath)
            );
        }
    }

    #[test]
    fn rejects_invalid_paths_missing_entries_and_invalid_utf8() {
        for path in [
            "", ".", "..", "./b", "dir/../b", "/b", "a//b", "a/", "a\\b", "C:/b", "a\0b",
        ] {
            let mut source = bundle();
            source.modules.insert(path.into(), String::new());
            assert_eq!(source.encode(), Err(BundleError::InvalidPath));
        }
        let mut manifest = bundle().manifest().unwrap();
        manifest.entry = "missing".into();
        assert_eq!(manifest.encode(), Err(BundleError::MissingEntry));
        let mut bytes = bundle().manifest().unwrap().encode().unwrap();
        bytes[3] = b'/';
        assert_eq!(
            SourceManifest::decode(&bytes),
            Err(BundleError::InvalidPath)
        );
        bytes[3] = 0xff;
        assert_eq!(
            SourceManifest::decode(&bytes),
            Err(BundleError::InvalidText)
        );

        let mut mixed = bundle();
        mixed.modules.insert(
            "assets/icon.png".into(),
            source_text("assets/icon.png", &[0xff, 0]).unwrap(),
        );
        assert_eq!(
            SourceBundle::decode(&mixed.encode().unwrap()).unwrap(),
            mixed
        );

        // Even an entry with the correct digest must be text.
        let mut manifest = bundle().manifest().unwrap();
        manifest.modules.insert("b".into(), content_hash(&[0xff]));
        let bad = [
            MAGIC,
            &manifest.encode().unwrap(),
            b"\x02\r\n\x01\xff\x01\xff\x00",
        ]
        .concat();
        assert_eq!(SourceBundle::decode(&bad), Err(BundleError::InvalidText));
    }

    #[test]
    fn rejects_wide_lengths_nonminimal_varints_and_suffixes() {
        let mut bytes = bundle().manifest().unwrap().encode().unwrap();
        let wide_map = [b"\x93\xde\x00\x02".as_slice(), &bytes[2..]].concat();
        let wide_path = [b"\x93\x82\xd9\x01".as_slice(), &bytes[3..]].concat();
        for bad in [wide_map, wide_path] {
            assert_eq!(
                SourceManifest::decode(&bad),
                Err(BundleError::InvalidEncoding)
            );
        }
        let mut frame = bundle().encode().unwrap();
        let start = MAGIC.len() + bytes.len();
        let bad = [&frame[..start], b"\x82\x00", &frame[start + 1..]].concat();
        assert_eq!(
            SourceBundle::decode(&bad),
            Err(BundleError::InvalidEncoding)
        );
        for end in 0..frame.len() {
            assert!(SourceBundle::decode(&frame[..end]).is_err());
        }
        bytes.push(0);
        frame.push(0);
        assert_eq!(
            SourceManifest::decode(&bytes),
            Err(BundleError::TrailingBytes)
        );
        assert_eq!(
            SourceBundle::decode(&frame),
            Err(BundleError::TrailingBytes)
        );
    }

    #[test]
    fn verifies_both_source_and_lock_digests_and_rejects_unknown_debug_tags() {
        let frame = bundle().encode().unwrap();
        for offset in [4, 2] {
            let mut damaged = frame.clone();
            damaged[frame.len() - offset] ^= 1;
            assert_eq!(
                SourceBundle::decode(&damaged),
                Err(BundleError::HashMismatch)
            );
        }
        let mut bad = frame;
        *bad.last_mut().unwrap() = 2;
        assert_eq!(
            SourceBundle::decode(&bad),
            Err(BundleError::InvalidEncoding)
        );
    }

    #[test]
    fn checks_bounds_before_reading_entries_and_accepts_the_maximum_count() {
        assert_eq!(
            SourceManifest::decode(b"\x93\xde\x10\x01"),
            Err(BundleError::LimitExceeded)
        );
        let mut source = bundle();
        source.modules = (0..MAX_MODULES)
            .map(|n| (n.to_string(), String::new()))
            .collect();
        source.entry = "0".into();
        source.modules.insert("0".into(), "é".repeat(128));
        assert_eq!(
            SourceBundle::decode(&source.encode().unwrap()).unwrap(),
            source
        );
        source.modules.insert("extra".into(), String::new());
        assert_eq!(source.encode(), Err(BundleError::LimitExceeded));
        assert_eq!(
            SourceBundle::decode(&vec![0; MAX_FRAME + 1]),
            Err(BundleError::LimitExceeded)
        );
    }
}
