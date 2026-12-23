//! An explicit one-shot read can retain a wider output than the host displays.
//! It creates no subscription and grants no access to a view's inputs.

use super::*;
use crate::{OutputWindow, output::row_cursor, usage};

impl Client {
    /// Preload one named export under the current reader's retention offer.
    /// The caller supplies a row bound within the session window. The result
    /// is false if the reader, retention policy, or available budget prevents
    /// preloading. A successful read is dormant immediately after delivery.
    pub async fn preload_export(
        &mut self,
        address: &Address,
        args: &Json,
        options: Read,
    ) -> Result<bool> {
        let Some(count) = options.count.filter(|n| *n != 0) else {
            return Err(usage("Give the preload an explicit row count").into());
        };
        let Some((replica, _)) = self.output_replica() else {
            return Ok(false);
        };
        let Ok(permit) = replica.ahead.clone().try_acquire_owned() else {
            return Ok(false);
        };
        if *replica.invalid.borrow() || now() >= replica.until {
            return Ok(false);
        }
        let mut follow = self.read_export(address, args, options, true).await?;
        // Regular mounted reads may displace dormant windows. Route this
        // receipt through the same validation and writer with no eviction.
        let Some(hold) = follow.hold.take() else {
            return Ok(false);
        };
        let snapshot = match OutputWindow::default().next(&mut follow).await {
            Ok(snapshot) => snapshot,
            Err(error) => {
                if !Replica::transient_read(error.as_ref()) {
                    hold.remove();
                }
                return Err(error);
            }
        };
        if snapshot["first"] != true
            || snapshot["rows"]
                .as_array()
                .is_none_or(|rows| rows.len() > count as usize)
        {
            hold.remove();
            return Err("Invalid one-shot output window".into());
        }
        let (done, completed) = tokio::sync::oneshot::channel();
        let mut key = hold.key();
        key.preload = Some((done, permit));
        // Even an optional read can report a new generation or loss of
        // authority. Use the same ordered, fail-closed queue as a mount.
        hold.replica.queue(Work::Confirm(key, snapshot));
        Ok(completed.await.is_ok_and(|expires| expires > now()) && !*replica.invalid.borrow())
    }
}

impl Replica {
    /// Read a subwindow by offset within the exact named export, arguments,
    /// cursor, projection and extent that were retained. A miss needs a new
    /// authorized read. Keep the returned expiry on the displayed window.
    pub fn load_window(
        &self,
        address: &Address,
        args: &Json,
        extent: &Read,
        offset: u32,
        count: u32,
    ) -> Result<Option<StoredOutput>> {
        if !extent.parameters.is_empty() || count == 0 {
            return Err(usage("Expected named arguments and a nonempty window").into());
        }
        let Some(limit) = extent.count else {
            return Err(usage("Expected a bounded output extent").into());
        };
        if offset.checked_add(count).is_none_or(|end| end > limit) {
            return Ok(None);
        }
        self.load_id(hold_id(address, args, extent)?, Some((offset, count)))
    }
}

// Only slice after checking every label of the complete retained extent.
// The ordinary baseline builder reissues the edits at their local offsets.
pub(super) fn select(snapshot: &mut Json, offset: u32, count: u32) -> Result<bool> {
    let Some(has_more) = snapshot["hasMore"].as_bool() else {
        return Ok(false);
    };
    let rows = snapshot["rows"]
        .as_array_mut()
        .ok_or("Missing output rows")?;
    let start = offset as usize;
    let end = start + count as usize;
    if start > rows.len() || (end > rows.len() && has_more) {
        return Ok(false);
    }
    let more = end < rows.len() || has_more;
    rows.truncate(end);
    rows.drain(..start);
    let address = rows
        .last()
        .map(|row| row["address"].as_str().ok_or("Missing row address"))
        .transpose()?;
    snapshot["after"] = row_cursor(address)?;
    snapshot["hasMore"] = Json::Bool(more);
    Ok(true)
}
