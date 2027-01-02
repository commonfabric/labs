//! What SQLite asks of its host in a browser. Tables in memory need no clock, and
//! nothing that they do depends on a random number.

#![allow(unsafe_code)]

const NOT_AVAILABLE: i32 = 1;

#[unsafe(no_mangle)]
extern "C" fn sqlite_wasm_sleep(_microseconds: u32) {}

#[unsafe(no_mangle)]
extern "C" fn sqlite_wasm_now_ms(_now: *mut i64) -> i32 {
    NOT_AVAILABLE
}

#[unsafe(no_mangle)]
extern "C" fn sqlite_wasm_random(_bytes: *mut u8, _len: usize) -> i32 {
    NOT_AVAILABLE
}

#[unsafe(no_mangle)]
extern "C" fn sqlite_wasm_tz_offset(_seconds: i64, _offset: *mut i32) -> i32 {
    NOT_AVAILABLE
}
