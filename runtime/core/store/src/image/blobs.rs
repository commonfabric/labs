//! Resolves immutable STORE-76 addresses on demand for one file-backed space.

use std::{collections::HashMap, sync::Mutex};

use rusqlite::OpenFlags;

use super::{
    Error, MemoryAccounting, Result, Value,
    storage::{Charge, arc_bytes},
};
use crate::{binding, schema::key::Kind};

type Hash = [u8; 32];

/// Bounds both cached payload bytes and index entries under the space budget.
const MAX_ENTRIES: usize = 65_536;
const MAX_BYTES: usize = 48 * 1024 * 1024;

struct Entry {
    hash: Hash,
    value: Box<[u8]>,
    prev: Option<usize>,
    next: Option<usize>,
    _charge: Charge,
}

#[derive(Default)]
struct Cache {
    reader: Option<binding::Database>,
    slots: Vec<Option<Entry>>,
    free: Vec<usize>,
    index: HashMap<Hash, usize>,
    head: Option<usize>,
    tail: Option<usize>,
    bytes: usize,
}

impl Cache {
    fn unlink(&mut self, idx: usize) {
        let (prev, next) = {
            let entry = self.slots[idx].as_ref().expect("Resident entry");
            (entry.prev, entry.next)
        };
        if let Some(p) = prev {
            self.slots[p].as_mut().expect("Prev entry").next = next;
        } else {
            self.head = next;
        }
        if let Some(n) = next {
            self.slots[n].as_mut().expect("Next entry").prev = prev;
        } else {
            self.tail = prev;
        }
        let entry = self.slots[idx].as_mut().expect("Resident entry");
        entry.prev = None;
        entry.next = None;
    }

    fn link_front(&mut self, idx: usize) {
        let old_head = self.head;
        if let Some(h) = old_head {
            self.slots[h].as_mut().expect("Head entry").prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        let entry = self.slots[idx].as_mut().expect("Resident entry");
        entry.prev = None;
        entry.next = old_head;
        self.head = Some(idx);
    }

    fn touch(&mut self, idx: usize) {
        if self.head != Some(idx) {
            self.unlink(idx);
            self.link_front(idx);
        }
    }

    fn insert_front(&mut self, hash: Hash, value: Box<[u8]>, charge: Charge) {
        let len = value.len();
        let entry = Entry {
            hash,
            value,
            prev: None,
            next: None,
            _charge: charge,
        };
        let idx = if let Some(slot) = self.free.pop() {
            self.slots[slot] = Some(entry);
            slot
        } else {
            let slot = self.slots.len();
            self.slots.push(Some(entry));
            slot
        };
        self.index.insert(hash, idx);
        self.link_front(idx);
        self.bytes += len;
    }

    /// Charges one verified value, shared by all fields with that address.
    fn admit(&mut self, arena: &MemoryAccounting, hash: Hash, bytes: Vec<u8>) {
        if let Some(&idx) = self.index.get(&hash) {
            self.touch(idx);
            return;
        }
        let len = bytes.len();
        let limit = arena.budget_bytes();
        let capacity = if limit <= 4 * 1024 * 1024 {
            limit / 4
        } else {
            MAX_BYTES.min(limit / 2)
        };
        if len <= capacity {
            let target = MemoryAccounting::usable(limit) - len;
            while !self.index.is_empty()
                && (self.index.len() >= MAX_ENTRIES
                    || self.bytes + len > capacity
                    || arena.total_bytes() > target)
            {
                self.evict();
            }
            if let Ok(charge) = arena.try_charge(len) {
                self.insert_front(hash, bytes.into_boxed_slice(), charge);
            }
        }
    }

    fn evict(&mut self) {
        let idx = self.tail.expect("Resident value");
        self.unlink(idx);
        let entry = self.slots[idx].take().expect("Resident value");
        self.index.remove(&entry.hash);
        self.free.push(idx);
        self.bytes -= entry.value.len();
    }
}

/// Shared by every version of every SQLite relation in a space.
pub(super) struct Blobs {
    pub(super) path: String,
    cache: Mutex<Cache>,
    work: std::sync::Arc<Mutex<binding::Work>>,
    _charge: Charge,
}

impl Blobs {
    pub(super) fn new(path: &str, arena: &MemoryAccounting, db: &binding::Database) -> Self {
        let bytes = arc_bytes::<Self>() + path.len();
        Self {
            path: path.into(),
            cache: Mutex::new(Cache::default()),
            work: db.blob_work.clone(),
            _charge: Charge::new(arena, bytes),
        }
    }

    pub(super) fn close_reader(&self) {
        self.cache.lock().expect("Blob cache").reader = None;
    }

    pub(super) fn bytes(&self) -> usize {
        self.cache.lock().expect("Blob cache").bytes
    }

    pub(super) fn trim_and_retry(
        &self,
        arena: &MemoryAccounting,
        target: usize,
        retry: impl FnOnce() -> Result<()>,
    ) -> Result<()> {
        let mut cache = self.cache.lock().expect("Blob cache");
        while arena.total_bytes() > target && !cache.index.is_empty() {
            cache.evict();
        }
        retry()
    }

    /// Offers the verified scan payload to the same cache as a field read.
    pub(super) fn remember(&self, arena: &MemoryAccounting, hash: Hash, bytes: Vec<u8>) {
        self.cache
            .lock()
            .expect("Blob cache")
            .admit(arena, hash, bytes);
    }

    /// Verifies the digest before decoding, including on uncached reads.
    pub(super) fn read(&self, arena: &MemoryAccounting, hash: Hash, kind: Kind) -> Result<Value> {
        let mut cache = self.cache.lock().expect("Blob cache");
        if let Some(&idx) = cache.index.get(&hash) {
            cache.touch(idx);
            let entry = cache.slots[idx].as_ref().expect("Resident entry");
            return Ok(kind.load(&entry.value)?);
        }

        let failure = |_| Error::Format("Cannot read external image value");
        if cache.reader.is_none() {
            let reader =
                binding::Database::connect(self.path.as_ref(), OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(failure)?;
            let configured = reader.batch("PRAGMA cache_size = -256");
            *self.work.lock().expect("Blob work") += reader.take_work();
            configured.map_err(failure)?;
            cache.reader = Some(reader);
        }
        let reader = cache.reader.as_ref().expect("Open blob reader");
        let bytes = binding::fetch_blob(reader, &hash);
        *self.work.lock().expect("Blob work") += reader.take_work();
        let bytes = bytes
            .map_err(failure)?
            .filter(|v| v.len() > binding::BLOB_THRESHOLD)
            .ok_or(Error::Format("Invalid external image value"))?;
        let value = kind.load(&bytes)?;
        cache.admit(arena, hash, bytes);
        Ok(value)
    }
}
