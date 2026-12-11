//! SQLite's FTS5 registration and position callbacks.

use commonfabric_core_oplib::{Fuel, tokenize};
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
    if !indexed {
        // The caller builds a quoted MATCH expression from already normalized terms.
        if text.len() < 11
            || text[0] != b'p'
            || text[9] != b'_'
            || !text[1..9].iter().all(u8::is_ascii_hexdigit)
        {
            return SQLITE_ERROR;
        }
        return unsafe { emit(context, 0, input, length, 0, length) };
    }
    let Some(body) = text.get(9..) else {
        return SQLITE_ERROR;
    };
    if text[8] != b'|' || !text[..8].iter().all(u8::is_ascii_hexdigit) {
        return SQLITE_ERROR;
    }
    let Ok(body) = str::from_utf8(body) else {
        return SQLITE_ERROR;
    };
    let mut fuel = Fuel::new(body.len() as u64);
    let Ok(tokens) = tokenize::utf8(body, &mut fuel) else {
        return SQLITE_ERROR;
    };
    for token in tokens {
        let mut qualified = Vec::with_capacity(10 + token.term.len());
        qualified.push(b'p');
        qualified.extend_from_slice(&text[..8]);
        qualified.push(b'_');
        qualified.extend_from_slice(token.term.as_bytes());
        // FTS5 consumes the temporary token synchronously; offsets address the document.
        let result = unsafe {
            emit(
                context,
                0,
                qualified.as_ptr().cast(),
                qualified.len() as c_int,
                (token.start_byte + 9) as c_int,
                (token.end_byte + 9) as c_int,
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
    let (Some(first), Some(next), Some(phrase_count)) =
        (api.xPhraseFirst, api.xPhraseNext, api.xPhraseCount)
    else {
        unsafe { sqlite3_result_error_code(output, SQLITE_ERROR) };
        return;
    };
    let phrases = unsafe { phrase_count(row) };
    if !(1..=32).contains(&phrases) {
        unsafe { sqlite3_result_error_code(output, SQLITE_ERROR) };
        return;
    }
    let mut counts = [[[0; 4]; 2]; 32];
    for (phrase, encoded) in counts.iter_mut().enumerate().take(phrases as usize) {
        // Read each phrase's position list directly. It is valid during this callback.
        let mut iterator = Fts5PhraseIter {
            a: ptr::null(),
            b: ptr::null(),
        };
        let (mut column, mut offset) = (0, 0);
        let result = unsafe {
            first(
                row,
                phrase as c_int,
                &mut iterator,
                &mut column,
                &mut offset,
            )
        };
        if result != SQLITE_OK {
            unsafe { sqlite3_result_error_code(output, result) };
            return;
        }
        let mut terms = [0_u32; 2];
        while column >= 0 {
            let Some(count) = terms.get_mut(column as usize) else {
                unsafe { sqlite3_result_error_code(output, SQLITE_ERROR) };
                return;
            };
            *count += 1;
            unsafe { next(row, &mut iterator, &mut column, &mut offset) };
        }
        *encoded = terms.map(u32::to_le_bytes);
    }
    let counts = counts[..phrases as usize].as_flattened().as_flattened();

    // SQLITE_TRANSIENT makes SQLite copy the result before the Rust buffer is dropped.
    unsafe {
        sqlite3_result_blob(
            output,
            counts.as_ptr().cast(),
            counts.len() as c_int,
            SQLITE_TRANSIENT(),
        )
    };
}

pub(super) fn register(db: &Connection) -> rusqlite::Result<()> {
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
            c"cf_row_terms".as_ptr(),
            ptr::null_mut(),
            &mut tokenizer,
            None,
        ))?;
        let register_function = (*api)
            .xCreateFunction
            .ok_or(rusqlite::Error::InvalidQuery)?;
        check(register_function(
            api,
            c"cf_row_frequencies".as_ptr(),
            ptr::null_mut(),
            Some(frequencies),
            None,
        ))
    }
}
