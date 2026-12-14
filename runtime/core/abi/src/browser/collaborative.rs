//! DATA-82 browser calls on `submit`. After CRAB v1, an all-ones u64
//! (an invalid gesture time) selects a stateless mapping request.
//! Input is the common UTF-16 length, committed and pending changes,
//! then positions in the pending document (offset, right association byte).
//! Output is committed-over-pending, pending-over-committed, then mapped
//! offsets. Lists, positions and string lengths use little-endian u32.

use super::*;
use commonfabric_core_ir::collaborative::{Change, Edit};

fn edit(read: &mut Reader<'_>, len: u32) -> Result<Edit> {
    let mut changes = Vec::new();
    for _ in 0..read.count(MAX_ITEMS, 12)? {
        changes.push(Change {
            from: read.u32()?,
            to: read.u32()?,
            insert: wire::text(read.text_bytes()?),
        });
    }
    Edit::new(len, changes).map_err(|_| Error::Arguments)
}

pub(super) fn map(mut read: Reader<'_>) -> Result<Writer> {
    let len = read.u32()?;
    let committed = edit(&mut read, len)?;
    let pending = edit(&mut read, len)?;
    let remote = committed
        .map(&pending, true)
        .map_err(|_| Error::Arguments)?;
    let local = pending
        .map(&committed, false)
        .map_err(|_| Error::Arguments)?;
    let mut out = Writer::success();
    for edit in [&remote, &local] {
        count(&mut out, edit.changes().len())?;
        for change in edit.changes() {
            out.u32(change.from)?;
            out.u32(change.to)?;
            out.text(&change.insert)?;
        }
    }
    let n = read.count(MAX_ITEMS, 5)?;
    out.len(n)?;
    for _ in 0..n {
        out.u32(
            remote
                .position(read.u32()?, boolean(&mut read)?)
                .map_err(|_| Error::Arguments)?,
        )?;
    }
    read.finish()?;
    Ok(out)
}
