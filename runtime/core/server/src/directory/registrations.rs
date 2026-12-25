//! Which homes one reading request has found on this host.
//!
//! A request of a delegated session checks its delegations many times, and each
//! check asks whether this host has the issuer's home (IDENT-21). The record of
//! the home is a file, which the request reads once. A change by this process
//! counts at once, and one by another process from the next request.

use std::{
    cell::RefCell,
    marker::PhantomData,
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

use super::{
    SpaceId,
    create::{Registration, read_registration},
};

/// Counts what this process does to the records of spaces and to the places
/// where they are.
static CHANGES: AtomicU64 = AtomicU64::new(0);

/// A home whose record was read.
struct Home {
    id: SpaceId,
    root: PathBuf,
    /// The count of changes before the read.
    changes: u64,
}

thread_local! {
    static FOUND: RefCell<Option<Vec<Home>>> = const { RefCell::new(None) };
}

/// While it exists, this thread runs one request, which need not read the
/// record of a home twice.
pub(crate) struct ReadOnce {
    outer: Option<Vec<Home>>,
    /// Keeps the value on its thread.
    _thread: PhantomData<*const ()>,
}

impl ReadOnce {
    pub(crate) fn enter() -> Self {
        Self {
            outer: FOUND.replace(Some(Vec::new())),
            _thread: PhantomData,
        }
    }
}

impl Drop for ReadOnce {
    fn drop(&mut self) {
        FOUND.set(self.outer.take());
    }
}

/// Makes every request read the records again. It is called after the change.
pub(super) fn changed() {
    CHANGES.fetch_add(1, Ordering::AcqRel);
}

/// Whether `root` has the record of the person's home `id`. Only a record that
/// says so is remembered. A failed read and any other record are not.
pub(super) fn is_home(root: &Path, id: SpaceId) -> bool {
    let changes = CHANGES.load(Ordering::Acquire);
    let known = |home: &Home| home.id == id && home.changes == changes && home.root == root;
    if FOUND.with_borrow(|found| found.iter().flatten().any(known)) {
        return true;
    }
    let home = matches!(
        read_registration(root, id),
        Ok(Registration::Active { owner, .. }) if owner == id
    );
    if home {
        FOUND.with_borrow_mut(|found| {
            if let Some(found) = found {
                found.retain(|home| home.id != id);
                found.push(Home {
                    id,
                    root: root.to_owned(),
                    changes,
                });
            }
        });
    }
    home
}

#[cfg(test)]
mod tests {
    use std::fs;

    use super::*;
    use crate::{HostResult, directory::sharded_path};

    /// Another process can write under the root of a mounted space.
    #[test]
    fn the_next_request_reads_what_another_process_wrote() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let id = [1; 32];
        let record = sharded_path(&dir.path().join("records"), id);
        fs::create_dir_all(record.parent().unwrap())?;
        let active = |owner| {
            serde_json::to_vec(&Registration::Active {
                owner,
                genesis: [2; 32],
                instance: [3; 32],
                generation: 1,
            })
        };
        {
            let _request = ReadOnce::enter();
            // What is not the record of a home is read again.
            assert!(!is_home(dir.path(), id));
            fs::write(&record, b"{")?;
            assert!(!is_home(dir.path(), id));
            fs::write(&record, active([4; 32])?)?;
            assert!(!is_home(dir.path(), id));
            fs::write(&record, active(id)?)?;
            assert!(is_home(dir.path(), id));
            assert!(!is_home(&dir.path().join("elsewhere"), id));
        }
        fs::write(&record, br#""Deleted""#)?;
        assert!(!is_home(dir.path(), id));
        let _request = ReadOnce::enter();
        assert!(!is_home(dir.path(), id));
        Ok(())
    }

    #[test]
    fn a_change_in_this_process_counts_at_once() -> HostResult<()> {
        let dir = tempfile::tempdir()?;
        let id = [1; 32];
        let record = sharded_path(&dir.path().join("records"), id);
        fs::create_dir_all(record.parent().unwrap())?;
        let active = Registration::Active {
            owner: id,
            genesis: [2; 32],
            instance: [3; 32],
            generation: 1,
        };
        fs::write(&record, serde_json::to_vec(&active)?)?;
        let _request = ReadOnce::enter();
        assert!(is_home(dir.path(), id));
        fs::remove_file(&record)?;
        changed();
        assert!(!is_home(dir.path(), id));
        Ok(())
    }
}
