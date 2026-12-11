//! SQLite's FTS5 extension ABI for the synthetic ASCII floor fixture.

use rusqlite::{Connection, ffi::*};
use std::{
    ffi::{c_char, c_int, c_void},
    ptr::{self, NonNull},
    slice,
};

type Token = unsafe extern "C" fn(*mut c_void, c_int, *const c_char, c_int, c_int, c_int) -> c_int;

unsafe extern "C" fn create(
    _context: *mut c_void,
    _args: *mut *const c_char,
    _len: c_int,
    out: *mut *mut Fts5Tokenizer,
) -> c_int {
    // SQLite provides its output slot. This tokenizer has no instance state.
    unsafe { out.write(NonNull::<Fts5Tokenizer>::dangling().as_ptr()) };
    SQLITE_OK
}

unsafe extern "C" fn destroy(_instance: *mut Fts5Tokenizer) {}

unsafe extern "C" fn tokenize(
    _instance: *mut Fts5Tokenizer,
    context: *mut c_void,
    flags: c_int,
    input: *const c_char,
    length: c_int,
    emit: Option<Token>,
) -> c_int {
    let Some(emit) = emit else {
        return SQLITE_ERROR;
    };
    if length <= 0 {
        return SQLITE_OK;
    }
    // SQLite owns the input bytes throughout this callback.
    let text = unsafe { slice::from_raw_parts(input.cast::<u8>(), length as usize) };
    let indexed = flags & FTS5_TOKENIZE_DOCUMENT != 0;
    let prefix = &text[..text.len().min(4)];
    if indexed
        && (prefix.len() != 4
            || !prefix.iter().all(u8::is_ascii_digit)
            || text.get(4) != Some(&b'|'))
    {
        return SQLITE_ERROR;
    }
    let mut index = if indexed { 5 } else { 0 };
    let mut qualified = [0_u8; 128];
    qualified[0] = b'c';
    qualified[1..1 + prefix.len()].copy_from_slice(prefix);
    while index < text.len() {
        if !text[index].is_ascii_alphanumeric() {
            index += 1;
            continue;
        }
        let start = index;
        while index < text.len() && text[index].is_ascii_alphanumeric() {
            index += 1;
        }
        let word = &text[start..index];
        let token = if indexed {
            let end = 5 + word.len();
            if end > qualified.len() {
                return SQLITE_ERROR;
            }
            qualified[5..end].copy_from_slice(word);
            &qualified[..end]
        } else {
            word
        };
        // The token slice lives for the duration of SQLite's synchronous callback.
        let result = unsafe {
            emit(
                context,
                0,
                token.as_ptr().cast(),
                token.len() as c_int,
                start as c_int,
                index as c_int,
            )
        };
        if result != SQLITE_OK {
            return result;
        }
    }
    SQLITE_OK
}

unsafe extern "C" fn frequencies(
    api: *const Fts5ExtensionApi,
    row: *mut Fts5Context,
    output: *mut sqlite3_context,
    _count: c_int,
    _args: *mut *mut sqlite3_value,
) {
    // FTS5 calls its auxiliary function with the active row and extension method table.
    let api = unsafe { &*api };
    let (Some(count), Some(instance)) = (api.xInstCount, api.xInst) else {
        unsafe { sqlite3_result_error_code(output, SQLITE_ERROR) };
        return;
    };
    let mut instances = 0;
    let result = unsafe { count(row, &mut instances) };
    if result != SQLITE_OK {
        unsafe { sqlite3_result_error_code(output, result) };
        return;
    }
    let mut terms = [0_i64; 3];
    for index in 0..instances {
        let (mut phrase, mut column, mut offset) = (0, 0, 0);
        let result = unsafe { instance(row, index, &mut phrase, &mut column, &mut offset) };
        if result != SQLITE_OK || !(0..3).contains(&phrase) {
            unsafe { sqlite3_result_error_code(output, SQLITE_ERROR) };
            return;
        }
        terms[phrase as usize] += 1;
    }
    if terms.iter().any(|term| *term > 255) {
        unsafe { sqlite3_result_error_code(output, SQLITE_ERROR) };
        return;
    }
    unsafe { sqlite3_result_int64(output, terms[0] | (terms[1] << 8) | (terms[2] << 16)) };
}

pub(in crate::native) fn register(db: &Connection) -> rusqlite::Result<()> {
    fn check(result: c_int) -> rusqlite::Result<()> {
        if result == SQLITE_OK {
            Ok(())
        } else {
            Err(rusqlite::Error::SqliteFailure(Error::new(result), None))
        }
    }

    struct Lookup(*mut sqlite3_stmt);
    impl Drop for Lookup {
        fn drop(&mut self) {
            // The prepared statement is owned by the lookup and finalized once.
            unsafe { sqlite3_finalize(self.0) };
        }
    }
    let mut lookup = ptr::null_mut();
    let mut api: *mut fts5_api = ptr::null_mut();
    // The statement and stack output pointer stay live until fts5() fills the pointer.
    let lookup = unsafe {
        check(sqlite3_prepare_v2(
            db.handle(),
            c"SELECT fts5(?1)".as_ptr(),
            -1,
            &mut lookup,
            ptr::null_mut(),
        ))?;
        let lookup = Lookup(lookup);
        check(sqlite3_bind_pointer(
            lookup.0,
            1,
            (&mut api as *mut *mut fts5_api).cast(),
            c"fts5_api_ptr".as_ptr(),
            None,
        ))?;
        let result = sqlite3_step(lookup.0);
        if result != SQLITE_ROW {
            return Err(rusqlite::Error::SqliteFailure(Error::new(result), None));
        }
        lookup
    };
    drop(lookup);
    if api.is_null() {
        return Err(rusqlite::Error::InvalidQuery);
    }
    let mut tokenizer = fts5_tokenizer {
        xCreate: Some(create),
        xDelete: Some(destroy),
        xTokenize: Some(tokenize),
    };
    // The API is connection-owned. SQLite copies the callback table on registration.
    unsafe {
        let register_tokenizer = (*api)
            .xCreateTokenizer
            .ok_or(rusqlite::Error::InvalidQuery)?;
        check(register_tokenizer(
            api,
            c"floor_ascii".as_ptr(),
            ptr::null_mut(),
            &mut tokenizer,
            None,
        ))?;
        let register_function = (*api)
            .xCreateFunction
            .ok_or(rusqlite::Error::InvalidQuery)?;
        check(register_function(
            api,
            c"floor_terms".as_ptr(),
            ptr::null_mut(),
            Some(frequencies),
            None,
        ))
    }
}
