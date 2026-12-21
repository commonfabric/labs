//! Ownership across this interface is specified in host/ui.h.
use super::*;
use std::{
    ffi::{CStr, CString, c_char},
    ptr,
    sync::Mutex,
};

enum Reader {
    Native(Frames),
    Page(web::Messages),
}

struct UiHost {
    _session: Session,
    frames: Mutex<Reader>,
    web: bool,
    events: channel::Sender<J>,
    stop: Mutex<Option<oneshot::Sender<()>>>,
}

// All input strings are borrowed for this call only.
#[unsafe(no_mangle)]
unsafe extern "C" fn ui_session_open(directory: *const c_char) -> *mut Session {
    if directory.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: The caller supplies a terminated path for this call.
    unsafe { CStr::from_ptr(directory) }
        .to_str()
        .ok()
        .and_then(|path| Session::open(Path::new(path)).ok())
        .map_or(ptr::null_mut(), |s| Box::into_raw(Box::new(s)))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ui_session_with_replica(
    directory: *const c_char,
    key: *const u8,
    length: usize,
) -> *mut Session {
    // SAFETY: The caller lends both inputs for this call.
    unsafe { with_key(directory, key, length, Session::with_replica) }
        .map_or(ptr::null_mut(), |s| Box::into_raw(Box::new(s)))
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ui_erase_local(
    directory: *const c_char,
    key: *const u8,
    length: usize,
) -> bool {
    // SAFETY: The caller lends both inputs for this call.
    unsafe { with_key(directory, key, length, Session::erase_local) }.is_some()
}

unsafe fn with_key<T>(
    directory: *const c_char,
    key: *const u8,
    length: usize,
    work: impl FnOnce(&Path, [u8; 32]) -> std::io::Result<T>,
) -> Option<T> {
    if directory.is_null() || key.is_null() || length != 32 {
        return None;
    }
    // SAFETY: The application lends a terminated path and exactly 32 bytes.
    let (path, key) = unsafe { (CStr::from_ptr(directory), *key.cast::<[u8; 32]>()) };
    let secret = Zeroizing::new(key);
    work(Path::new(path.to_str().ok()?), *secret).ok()
}

#[unsafe(no_mangle)]
extern "C" fn ui_session_forget_replica(session: Option<&Session>) -> bool {
    session.is_some_and(|s| s.forget_replica().is_ok())
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ui_session_close(session: *mut Session) {
    if !session.is_null() {
        // SAFETY: The owner has finished opening surfaces and transfers this handle once.
        drop(unsafe { Box::from_raw(session) });
    }
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ui_surface_open(
    session: Option<&Session>,
    app: *const c_char,
    target: *const c_char,
    focus: u64,
) -> *mut UiHost {
    let open = || -> Option<UiHost> {
        if app.is_null() || target.is_null() {
            return None;
        }
        // SAFETY: Both language bindings supply terminated UTF-8 buffers.
        let [app, target] = [app, target].map(|s| unsafe { CStr::from_ptr(s) }.to_str());
        let stream = session?.surface_at(app.ok()?, target.ok()?, focus).ok()?;
        Some(UiHost {
            _session: stream.session,
            frames: Mutex::new(Reader::Native(stream.frames)),
            web: false,
            events: stream.events,
            stop: Mutex::new(Some(stream.stop)),
        })
    };
    open().map_or(ptr::null_mut(), |h| Box::into_raw(Box::new(h)))
}

/// The address is provided by the embedding application, never by script.
#[unsafe(no_mangle)]
unsafe extern "C" fn ui_web_open(session: Option<&Session>, address: *const c_char) -> *mut UiHost {
    if address.is_null() {
        return ptr::null_mut();
    }
    // SAFETY: The caller lends a terminated address through open.
    unsafe { CStr::from_ptr(address) }
        .to_str()
        .ok()
        .and_then(|s| session?.web(s).ok())
        .map_or(ptr::null_mut(), |view| {
            Box::into_raw(Box::new(UiHost {
                _session: view._session,
                frames: Mutex::new(Reader::Page(view.frames)),
                web: true,
                events: view.events,
                stop: Mutex::new(Some(view.stop)),
            }))
        })
}

#[unsafe(no_mangle)]
extern "C" fn ui_web_decide(host: Option<&UiHost>, seq: u64, id: u64, confirmed: bool) -> bool {
    host.is_some_and(|h| {
        h.web
            && h._session.ensure_open().is_ok()
            && h.events
                .try_send(json!({"kind":"decision","seq":seq,"id":id,"confirmed":confirmed}))
                .is_ok()
    })
}

#[unsafe(no_mangle)]
extern "C" fn ui_next(host: &UiHost) -> *mut c_char {
    host.frames
        .lock()
        .ok()
        .and_then(|mut r| match &mut *r {
            Reader::Native(frames) => frames.recv().ok(),
            Reader::Page(rx) => rx.blocking_recv(),
        })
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
    if host._session.ensure_open().is_err()
        || bytes.is_null()
        || len > if host.web { 1 << 20 } else { 8192 }
    {
        return false;
    }
    // SAFETY: The caller keeps its contiguous buffer alive until this returns.
    let data = unsafe { std::slice::from_raw_parts(bytes, len) };
    serde_json::from_slice::<J>(data).is_ok_and(|e| {
        if host.web {
            return web::report(&e) && host.events.try_send(e).is_ok();
        }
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
unsafe extern "C" fn ui_surface_close(host: *mut UiHost) {
    // SAFETY: Called by the owner after the last borrow, exactly once.
    if !host.is_null() {
        drop(unsafe { Box::from_raw(host) })
    }
}

/// Shares the session with trusted application code. The JSON request is
/// copied during this call and the feed owns its own cancellation signal.
#[unsafe(no_mangle)]
unsafe extern "C" fn ui_request_open(
    session: Option<&Session>,
    bytes: *const u8,
    len: usize,
) -> *mut Feed {
    if bytes.is_null() || len > 1_048_576 {
        return ptr::null_mut();
    }
    // SAFETY: The caller lends a contiguous input buffer for this call.
    let data = unsafe { std::slice::from_raw_parts(bytes, len) };
    serde_json::from_slice(data)
        .ok()
        .and_then(|input| session?.request(input).ok())
        .map_or(ptr::null_mut(), |feed| Box::into_raw(Box::new(feed)))
}

#[unsafe(no_mangle)]
extern "C" fn ui_receive(feed: &Feed) -> *mut c_char {
    feed.receive()
        .and_then(|v| CString::new(v.to_string()).ok())
        .map_or(ptr::null_mut(), CString::into_raw)
}

#[unsafe(no_mangle)]
extern "C" fn ui_cancel(feed: &Feed) {
    feed.cancel();
}

#[unsafe(no_mangle)]
unsafe extern "C" fn ui_feed_close(feed: *mut Feed) {
    if !feed.is_null() {
        // SAFETY: The caller has joined the reader and transfers ownership once.
        drop(unsafe { Box::from_raw(feed) });
    }
}
