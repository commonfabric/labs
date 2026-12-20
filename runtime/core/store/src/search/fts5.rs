//! The FTS5 tokenizer and posting-count auxiliary function.

#![allow(unsafe_code)]

use std::{
    ffi::{c_char, c_int, c_void},
    ptr::{self, NonNull},
    slice, str,
};

use commonfabric_core_oplib::{Fuel, search::MAX_TERM_BYTES, text::Text, tokenize};
use libsqlite3_sys as ffi;
use rusqlite::{Connection, Error, Result};

const HEADER_LEN: usize = 17;
// Leave one byte beyond the longest accepted query. A longer document
// token shares every searchable prefix but cannot equal an exact query.
const _: () = assert!(HEADER_LEN + MAX_TERM_BYTES < 32_768);

pub(super) fn header(part: i64) -> String {
    format!("~{part:016x}")
}

fn check(code: c_int) -> Result<()> {
    if code == ffi::SQLITE_OK {
        Ok(())
    } else {
        Err(Error::SqliteFailure(ffi::Error::new(code), None))
    }
}

struct Statement(*mut ffi::sqlite3_stmt);

impl Drop for Statement {
    fn drop(&mut self) {
        // SAFETY: this guard owns the prepared statement. A null handle is
        // also valid for finalize when preparation did not yield a statement.
        unsafe { ffi::sqlite3_finalize(self.0) };
    }
}

/// Registers callbacks once per SQLite connection.
pub(in crate::search) fn register(db: &Connection) -> Result<()> {
    let mut api = ptr::null_mut::<ffi::fts5_api>();
    let mut statement = Statement(ptr::null_mut());
    // SAFETY: the Connection owns the handle and outlives all calls below.
    // The bound pointer targets a stack slot that outlives the statement.
    // FTS5 owns the returned API table until this connection closes. It copies
    // the tokenizer vtable and installs static callbacks with no user data.
    unsafe {
        check(ffi::sqlite3_prepare_v2(
            db.handle(),
            c"SELECT fts5(?1)".as_ptr(),
            -1,
            &mut statement.0,
            ptr::null_mut(),
        ))?;
        check(ffi::sqlite3_bind_pointer(
            statement.0,
            1,
            (&raw mut api).cast(),
            c"fts5_api_ptr".as_ptr(),
            None,
        ))?;
        let code = ffi::sqlite3_step(statement.0);
        if code != ffi::SQLITE_ROW {
            check(code)?;
            return Err(Error::InvalidQuery);
        }
        let api = NonNull::new(api).ok_or(Error::InvalidQuery)?;
        let methods = api.as_ref();
        let mut tokenizer = ffi::fts5_tokenizer {
            xCreate: Some(create),
            xDelete: Some(delete),
            xTokenize: Some(tokenize_field),
        };
        let mut installed = ffi::fts5_tokenizer {
            xCreate: None,
            xDelete: None,
            xTokenize: None,
        };
        let mut context = ptr::null_mut();
        let find = methods.xFindTokenizer.ok_or(Error::InvalidQuery)?;
        if find(api.as_ptr(), c"core".as_ptr(), &mut context, &mut installed) == ffi::SQLITE_OK {
            return if installed
                .xTokenize
                .is_some_and(|callback| std::ptr::fn_addr_eq(callback, tokenize_field as Tokenizer))
            {
                Ok(())
            } else {
                Err(Error::InvalidQuery)
            };
        }
        check(methods.xCreateFunction.ok_or(Error::InvalidQuery)?(
            api.as_ptr(),
            c"cf_term_counts".as_ptr(),
            ptr::null_mut(),
            Some(auxiliary),
            None,
        ))?;
        check(methods.xCreateTokenizer.ok_or(Error::InvalidQuery)?(
            api.as_ptr(),
            c"core".as_ptr(),
            ptr::null_mut(),
            &mut tokenizer,
            None,
        ))
    }
}

type Emit = unsafe extern "C" fn(*mut c_void, c_int, *const c_char, c_int, c_int, c_int) -> c_int;
type Tokenizer = unsafe extern "C" fn(
    *mut ffi::Fts5Tokenizer,
    *mut c_void,
    c_int,
    *const c_char,
    c_int,
    Option<Emit>,
) -> c_int;

unsafe extern "C" fn create(
    _: *mut c_void,
    _: *mut *const c_char,
    args: c_int,
    out: *mut *mut ffi::Fts5Tokenizer,
) -> c_int {
    if args != 0 {
        return ffi::SQLITE_ERROR;
    }
    // SAFETY: FTS5 passes its writable out-parameter. The tokenizer is
    // stateless, so the non-null sentinel carries identity without storage.
    unsafe { *out = NonNull::dangling().as_ptr() };
    ffi::SQLITE_OK
}

unsafe extern "C" fn delete(_: *mut ffi::Fts5Tokenizer) {}

unsafe extern "C" fn tokenize_field(
    _: *mut ffi::Fts5Tokenizer,
    context: *mut c_void,
    flags: c_int,
    text: *const c_char,
    length: c_int,
    callback: Option<Emit>,
) -> c_int {
    let (Ok(length), Some(callback)) = (usize::try_from(length), callback) else {
        return ffi::SQLITE_ERROR;
    };
    if text.is_null() || length < HEADER_LEN {
        return ffi::SQLITE_ERROR;
    }
    // SAFETY: FTS5 keeps this input buffer live for the callback invocation.
    let bytes = unsafe { slice::from_raw_parts(text.cast::<u8>(), length) };
    let (header, body) = bytes.split_at(HEADER_LEN);
    if header[0] != b'~' || !header[1..].iter().all(u8::is_ascii_hexdigit) {
        return ffi::SQLITE_ERROR;
    }
    if flags & ffi::FTS5_TOKENIZE_QUERY != 0 {
        // The query builder already normalized the token and quotes it as a
        // single phrase. Folding twice can change the normalization.
        if body.is_empty() || body.len() > MAX_TERM_BYTES {
            return ffi::SQLITE_TOOBIG;
        }
        // SAFETY: the callback and context come from FTS5. The input is still
        // live and length originated as a non-negative C int.
        return unsafe { callback(context, 0, text, length as c_int, 0, length as c_int) };
    }
    let fuel = &mut Fuel::new(u64::MAX);
    let tokens = match str::from_utf8(body) {
        Ok(text) => tokenize::utf8(text, fuel),
        Err(_) => Text::from_index_key(body).and_then(|text| tokenize::tokenize(&text, fuel)),
    };
    let Ok(tokens) = tokens else {
        return ffi::SQLITE_ERROR;
    };
    let mut qualified = header.to_vec();
    for token in tokens {
        let term = token.term.as_bytes();
        qualified.truncate(HEADER_LEN);
        qualified.extend_from_slice(&term[..term.len().min(MAX_TERM_BYTES + 1)]);
        // SAFETY: FTS5 consumes the token bytes during this call. The offsets
        // describe a range of the live input including its fixed header.
        let code = unsafe {
            callback(
                context,
                0,
                qualified.as_ptr().cast(),
                qualified.len() as c_int,
                (HEADER_LEN + token.start_byte) as c_int,
                (HEADER_LEN + token.end_byte) as c_int,
            )
        };
        if code != ffi::SQLITE_OK {
            return code;
        }
    }
    ffi::SQLITE_OK
}

unsafe extern "C" fn auxiliary(
    api: *const ffi::Fts5ExtensionApi,
    row: *mut ffi::Fts5Context,
    result: *mut ffi::sqlite3_context,
    arguments: c_int,
    _: *mut *mut ffi::sqlite3_value,
) {
    // SAFETY: SQLite lends the API, row, and result handles to this
    // invocation. Each function uses the current MATCH row only.
    unsafe {
        if arguments != 0 {
            ffi::sqlite3_result_error_code(result, ffi::SQLITE_MISUSE);
            return;
        }
        match posting_counts(&*api, row) {
            Ok(bytes) => ffi::sqlite3_result_blob64(
                result,
                bytes.as_ptr().cast(),
                bytes.len() as u64,
                ffi::SQLITE_TRANSIENT(),
            ),
            Err(code) => ffi::sqlite3_result_error_code(result, code),
        }
    }
}

/// Encodes field lengths, followed by one field-count vector per query phrase.
unsafe fn posting_counts(
    api: &ffi::Fts5ExtensionApi,
    row: *mut ffi::Fts5Context,
) -> std::result::Result<Vec<u8>, c_int> {
    let column_count = api.xColumnCount.ok_or(ffi::SQLITE_ERROR)?;
    let column_size = api.xColumnSize.ok_or(ffi::SQLITE_ERROR)?;
    let phrase_count = api.xPhraseCount.ok_or(ffi::SQLITE_ERROR)?;
    let first = api.xPhraseFirst.ok_or(ffi::SQLITE_ERROR)?;
    let next = api.xPhraseNext.ok_or(ffi::SQLITE_ERROR)?;
    // SAFETY: each out-parameter lives for its call, and SQLite owns the
    // posting buffers borrowed by the iterator until this function returns.
    unsafe {
        let columns = column_count(row);
        let phrases = phrase_count(row);
        let mut output = Vec::new();
        for column in 0..columns {
            let mut length = 0;
            let code = column_size(row, column, &mut length);
            if code != ffi::SQLITE_OK {
                return Err(code);
            }
            output.extend_from_slice(&length.to_le_bytes());
        }
        let mut counts = vec![0u32; columns as usize];
        for phrase in 0..phrases {
            counts.fill(0);
            let mut iter = ffi::Fts5PhraseIter {
                a: ptr::null(),
                b: ptr::null(),
            };
            let (mut column, mut offset) = (-1, 0);
            let code = first(row, phrase, &mut iter, &mut column, &mut offset);
            if code != ffi::SQLITE_OK {
                return Err(code);
            }
            while column >= 0 {
                let count = counts.get_mut(column as usize).ok_or(ffi::SQLITE_CORRUPT)?;
                *count += 1;
                next(row, &mut iter, &mut column, &mut offset);
            }
            for count in &counts {
                output.extend_from_slice(&count.to_le_bytes());
            }
        }
        Ok(output)
    }
}
