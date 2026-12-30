//! An operator's record of the store work each request to a space did.
//!
//! When `CF_WORK_LOG` names a file, the directory appends one JSON line
//! for each request it serves: the kind of request, the rows and pages the
//! space's projection reader read for it, and under `writer` what the
//! space's writer connection read, wrote and synced for it. These counts are
//! the store binding's own (TGT-5), taken around the request, so the code
//! that serves the request does not report them. `micros` is the
//! time from the request's entry into the directory, with its space's turn
//! held, to its outcome, which is a server figure's endpoint (TGT-2). It
//! includes waking the space. `hydration_rows` counts the subset of
//! `rows_decoded` used to load the shared image on each connection.
//! `read_steps` counts the SQLite virtual machine instructions that read
//! statements executed.
//!
//! `projections` is not a count of the store. The code that serves the request
//! counts how often `project_with()` collected the rows of an instance
//! of this space, even when they were in memory. An instance that the page refers
//! to counts too. Like the rows, it leaves out the instances of other spaces. It
//! does not grow with the pages that other people have open. The rows do.

use std::{fs::OpenOptions, io::Write, path::PathBuf, sync::OnceLock, time::Duration};

use super::create::Live;
use crate::{http::socket::Request, protocol::ClientMessage};

fn path() -> Option<&'static PathBuf> {
    static PATH: OnceLock<Option<PathBuf>> = OnceLock::new();
    PATH.get_or_init(|| std::env::var_os("CF_WORK_LOG").map(PathBuf::from))
        .as_ref()
}

/// The request's kind, or `None` when no record is kept.
pub(super) fn kind(request: &Request) -> Option<&'static str> {
    path()?;
    Some(match request {
        Request::View(ClientMessage::Subscribe(_), _) => "subscribe",
        Request::View(ClientMessage::Window(_), _) => "window",
        Request::View(ClientMessage::Event(_), _) => "event",
        _ => "other",
    })
}

/// Sets the counters of a space to zero before it serves a request.
pub(super) fn begin(live: &Live) {
    live.reader.borrow().take_work();
    live.core.store().take_work();
    live.application.projections.take();
}

/// Appends one request's line, with what the space counted since `begin()`. A
/// failure to write it does not fail the request.
pub(super) fn record(kind: &str, elapsed: Duration, live: &Live) {
    let Some(path) = path() else {
        return;
    };
    let work = live.reader.borrow().take_work();
    let writer = live.core.store().take_work();
    let line = format!(
        concat!(
            "{{\"request\":\"{}\",\"micros\":{},\"projections\":{},\"rows_read\":{},\"rows_decoded\":{},\"hydration_rows\":{},\"pages_read\":{},\"read_steps\":{},",
            "\"writer\":{{\"rows_decoded\":{},\"hydration_rows\":{},\"rows_read\":{},\"read_steps\":{},\"pages_read\":{},\"bytes_read\":{},",
            "\"bytes_written\":{},\"syncs\":{},\"transactions\":{}}}}}\n"
        ),
        kind,
        elapsed.as_micros(),
        live.application.projections.take(),
        work.rows_read,
        work.rows_decoded,
        work.hydration_rows,
        work.pages_read,
        work.read_steps,
        writer.rows_decoded,
        writer.hydration_rows,
        writer.rows_read,
        writer.read_steps,
        writer.pages_read,
        writer.bytes_read,
        writer.bytes_written,
        writer.syncs,
        writer.transactions,
    );
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}
