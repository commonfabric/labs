//! Keeps parsed plan locks. Each composition of an instance reads the lock of
//! its plan, and a page can compose thousands of instances of one plan.

use commonfabric_core_compiler::PlanLock;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex, PoisonError},
};

/// The number of locks and the size of their sources that the process keeps.
const LOCKS: usize = 64;
const BYTES: usize = 4 * 1024 * 1024;

/// The most recently used lock comes first.
#[derive(Default)]
struct Kept(VecDeque<(Box<[u8]>, Arc<PlanLock>)>);

impl Kept {
    fn get(&mut self, bytes: &[u8]) -> Option<Arc<PlanLock>> {
        let at = self.0.iter().position(|(kept, _)| **kept == *bytes)?;
        let entry = self.0.remove(at)?;
        let lock = entry.1.clone();
        self.0.push_front(entry);
        Some(lock)
    }

    fn insert(&mut self, bytes: &[u8], lock: Arc<PlanLock>) {
        if self.get(bytes).is_some() {
            return;
        }
        self.0.push_front((bytes.into(), lock));
        while self.0.len() > LOCKS || self.bytes() > BYTES {
            self.0.pop_back();
        }
    }

    fn bytes(&self) -> usize {
        self.0.iter().map(|(bytes, _)| bytes.len()).sum()
    }
}

static KEPT: Mutex<Kept> = Mutex::new(Kept(VecDeque::new()));

/// Parses the lock that a space stores beside a plan.
pub(crate) fn parsed(bytes: &[u8]) -> Option<Arc<PlanLock>> {
    let kept = || KEPT.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(lock) = kept().get(bytes) {
        return Some(lock);
    }
    let lock = Arc::new(PlanLock::parse(std::str::from_utf8(bytes).ok()?).ok()?);
    kept().insert(bytes, lock.clone());
    Some(lock)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn source(n: usize) -> Vec<u8> {
        let lock = PlanLock::new(format!("{n:064x}")).unwrap();
        lock.to_json().unwrap().into_bytes()
    }

    #[test]
    fn a_lock_is_parsed_once_and_belongs_to_its_bytes() {
        let first = parsed(&source(1)).unwrap();
        assert!(Arc::ptr_eq(&first, &parsed(&source(1)).unwrap()));
        assert_ne!(first.lineage, parsed(&source(2)).unwrap().lineage);
        assert!(parsed(b"no lock").is_none());
        assert!(parsed(&[0xff]).is_none());
    }

    #[test]
    fn the_least_recently_used_locks_are_dropped() {
        let mut kept = Kept::default();
        let lock = parsed(&source(3)).unwrap();
        for n in 0..LOCKS {
            kept.insert(&source(n), lock.clone());
        }
        assert!(kept.get(&source(0)).is_some());
        kept.insert(&source(LOCKS), lock.clone());
        assert_eq!(kept.0.len(), LOCKS);
        assert!(kept.get(&source(0)).is_some());
        assert!(kept.get(&source(1)).is_none());

        kept.insert(&vec![0; BYTES], lock.clone());
        assert_eq!(kept.0.len(), 1);
        // A lock that is too large on its own is not kept.
        kept.insert(&vec![0; BYTES + 1], lock);
        assert!(kept.0.is_empty());
    }
}
