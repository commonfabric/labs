//! Resolves immutable STORE-76 addresses on demand for one file-backed space.

use std::sync::Mutex;

use rusqlite::{Connection, OpenFlags};

use super::{
    Error, MemoryAccounting, Result, Value,
    storage::{Charge, arc_bytes},
};
use crate::{binding, schema::key::Kind};

type Hash = [u8; 32];

/// A short, move-to-front list bounds both lookup work and metadata.
const ENTRIES: usize = 64;
const MAX_BYTES: usize = 8 * 1024 * 1024;

struct Entry {
    hash: Hash,
    value: Box<[u8]>,
    _charge: Charge,
}

#[derive(Default)]
struct Cache {
    reader: Option<Connection>,
    entries: Vec<Entry>,
    bytes: usize,
}

impl Cache {
    fn evict(&mut self) {
        let entry = self.entries.pop().expect("Resident value");
        self.bytes -= entry.value.len();
    }
}

/// Shared by every version of every SQLite relation in a space.
pub(super) struct Blobs {
    pub(super) path: String,
    cache: Mutex<Cache>,
    _charge: Charge,
}

impl Blobs {
    pub(super) fn new(path: &str, arena: &MemoryAccounting) -> Self {
        let cache = Cache {
            entries: Vec::with_capacity(ENTRIES),
            ..Cache::default()
        };
        let bytes =
            arc_bytes::<Self>() + path.len() + cache.entries.capacity() * size_of::<Entry>();
        Self {
            path: path.into(),
            cache: Mutex::new(cache),
            _charge: Charge::new(arena, bytes),
        }
    }

    pub(super) fn close_reader(&self) {
        self.cache.lock().expect("Blob cache").reader = None;
    }

    pub(super) fn bytes(&self) -> usize {
        self.cache.lock().expect("Blob cache").bytes
    }

    pub(super) fn trim(&self, arena: &MemoryAccounting, target: usize) {
        let mut cache = self.cache.lock().expect("Blob cache");
        while arena.total_bytes() > target && !cache.entries.is_empty() {
            cache.evict();
        }
    }

    /// Verifies the digest before decoding, including on uncached reads.
    pub(super) fn read(&self, arena: &MemoryAccounting, hash: Hash, kind: Kind) -> Result<Value> {
        let mut cache = self.cache.lock().expect("Blob cache");
        if let Some(at) = cache.entries.iter().position(|entry| entry.hash == hash) {
            cache.entries[..=at].rotate_right(1);
            return Ok(kind.load(&cache.entries[0].value)?);
        }

        let failure = |_| Error::Format("Cannot read external image value");
        if cache.reader.is_none() {
            let reader = Connection::open_with_flags(&self.path, OpenFlags::SQLITE_OPEN_READ_ONLY)
                .map_err(failure)?;
            reader
                .pragma_update(None, "cache_size", -256)
                .map_err(failure)?;
            cache.reader = Some(reader);
        }
        let reader = cache.reader.as_ref().expect("Open blob reader");
        let bytes: Vec<u8> = reader
            .query_row("SELECT bytes FROM blobs WHERE hash = ?", [hash], |r| {
                r.get(0)
            })
            .map_err(failure)?;
        if binding::external_hash(&bytes) != Some(hash) {
            return Err(Error::Format("Invalid external image value"));
        }
        let value = kind.load(&bytes)?;
        let len = bytes.len();
        let limit = arena.budget_bytes();
        let capacity = MAX_BYTES.min(limit / 4);
        if len <= capacity {
            let target = MemoryAccounting::usable(limit) - len;
            while !cache.entries.is_empty()
                && (cache.entries.len() == ENTRIES
                    || cache.bytes + len > capacity
                    || arena.total_bytes() > target)
            {
                cache.evict();
            }
            if let Ok(charge) = arena.try_charge(len) {
                cache.entries.insert(
                    0,
                    Entry {
                        hash,
                        value: bytes.into_boxed_slice(),
                        _charge: charge,
                    },
                );
                cache.bytes += len;
            }
        }
        Ok(value)
    }
}
