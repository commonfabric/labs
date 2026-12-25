//! An operator's record of the store work each request to a space did.
//!
//! When `CF_WORK_LOG` names a file, the directory appends one JSON line
//! for each request it serves: the kind of request, the rows and pages the
//! space's projection reader read for it, and under `writer` what the
//! space's writer connection read, wrote and synced for it. The counts are
//! the store binding's own (TGT-5), taken around the request, so the code
//! that serves the request does not report its own work. `micros` is the
//! time from the request's entry into the directory, with its space's turn
//! held, to its outcome, which is a server figure's endpoint (TGT-2). It
//! includes waking the space. `hydration_rows` counts the subset of
//! `rows_decoded` used to load the shared image on each connection.

use std::{fs::OpenOptions, io::Write, path::PathBuf, sync::OnceLock, time::Duration};

use commonfabric_core_store::binding::Work;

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

/// Appends one request's line. A failure to write it does not fail the
/// request.
pub(super) fn record(kind: &str, elapsed: Duration, work: Work, writer: Work) {
    let Some(path) = path() else {
        return;
    };
    let counts = commonfabric_core_store::measure::take()
        .into_iter()
        .map(|(name, n)| format!("\"{name}\":{n}"))
        .collect::<Vec<_>>()
        .join(",");
    let counts = format!("{{{counts}}}");
    let line = format!(
        concat!(
            "{{\"request\":\"{}\",\"micros\":{},\"rows_read\":{},\"rows_decoded\":{},\"hydration_rows\":{},\"pages_read\":{},",
            "\"writer\":{{\"rows_decoded\":{},\"hydration_rows\":{},\"rows_read\":{},\"pages_read\":{},\"bytes_read\":{},",
            "\"bytes_written\":{},\"syncs\":{},\"transactions\":{}}},\"counts\":{}}}\n"
        ),
        kind,
        elapsed.as_micros(),
        work.rows_read,
        work.rows_decoded,
        work.hydration_rows,
        work.pages_read,
        writer.rows_decoded,
        writer.hydration_rows,
        writer.rows_read,
        writer.pages_read,
        writer.bytes_read,
        writer.bytes_written,
        writer.syncs,
        writer.transactions,
        counts,
    );
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = file.write_all(line.as_bytes());
    }
}
