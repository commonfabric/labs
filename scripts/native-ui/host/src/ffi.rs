//! Ownership across this interface is specified in host/ui.h.
use super::*;
use std::{
    ffi::{CStr, CString, c_char},
    ptr,
    sync::Mutex,
};

struct UiHost {
    frames: Mutex<mpsc::Receiver<J>>,
    events: channel::Sender<J>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
}

// All input strings are borrowed for this call only.
#[unsafe(no_mangle)]
unsafe extern "C" fn ui_open(
    directory: *const c_char,
    app: *const c_char,
    target: *const c_char,
    focus: u64,
) -> *mut UiHost {
    let open = || -> Option<UiHost> {
        if directory.is_null() || app.is_null() || target.is_null() {
            return None;
        }
        // SAFETY: Both language bindings supply terminated UTF-8 buffers.
        let [dir, app, target] =
            [directory, app, target].map(|s| unsafe { CStr::from_ptr(s) }.to_str());
        let stream = Stream::open_at(Path::new(dir.ok()?), app.ok()?, target.ok()?, focus).ok()?;
        Some(UiHost {
            frames: Mutex::new(stream.frames),
            events: stream.events,
            stop: Mutex::new(Some(stream.stop)),
        })
    };
    open().map_or(ptr::null_mut(), |h| Box::into_raw(Box::new(h)))
}

#[unsafe(no_mangle)]
extern "C" fn ui_next(host: &UiHost) -> *mut c_char {
    host.frames
        .lock()
        .ok()
        .and_then(|r| r.recv().ok())
        .and_then(|v| CString::new(v.to_string()).ok())
        .map_or(ptr::null_mut(), CString::into_raw)
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ui_release(frame: *mut c_char) {
    // SAFETY: The caller transfers the exact buffer returned from ui_next once.
    if !frame.is_null() {
        drop(unsafe { CString::from_raw(frame) })
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ui_event(host: &UiHost, bytes: *const u8, len: usize) -> bool {
    if bytes.is_null() || len > 8192 {
        return false;
    }
    // SAFETY: The caller keeps its contiguous buffer alive until this returns.
    let data = unsafe { std::slice::from_raw_parts(bytes, len) };
    serde_json::from_slice::<J>(data).is_ok_and(|e| {
        e["action"].as_str().is_some_and(|s| !s.is_empty())
            && e["value"].is_u64()
            && e["text"].is_string()
            && host.events.try_send(e).is_ok()
    })
}

#[unsafe(no_mangle)]
extern "C" fn ui_stop(host: &UiHost) {
    if let Ok(mut tx) = host.stop.lock() {
        tx.take();
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ui_close(host: *mut UiHost) {
    // SAFETY: Called by the owner after the last borrow, exactly once.
    if !host.is_null() {
        drop(unsafe { Box::from_raw(host) })
    }
}
