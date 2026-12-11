//! Connection-local counters at the SQLite binding.

use rusqlite::{Connection, Result, ffi};

pub struct PageCounts {
    pub hits: u32,
    pub misses: u32,
}

/// Reads cumulative pager counters without resetting another observer's baseline.
pub fn page_counts(db: &Connection) -> Result<PageCounts> {
    Ok(PageCounts {
        hits: count(db, ffi::SQLITE_DBSTATUS_CACHE_HIT)?,
        misses: count(db, ffi::SQLITE_DBSTATUS_CACHE_MISS)?,
    })
}

#[allow(unsafe_code)]
fn count(db: &Connection, counter: i32) -> Result<u32> {
    let mut current = 0;
    let mut highwater = 0;
    // The connection stays borrowed and SQLite writes both outputs during this call.
    let rc =
        unsafe { ffi::sqlite3_db_status(db.handle(), counter, &mut current, &mut highwater, 0) };
    if rc != ffi::SQLITE_OK {
        return Err(rusqlite::Error::SqliteFailure(ffi::Error::new(rc), None));
    }
    Ok(current as u32)
}
