#![deny(unsafe_op_in_unsafe_fn)]

//! WASM ABI entrypoint for `@commonfabric/compiled-runtime`.
//! All verification, execution, binary tuple decoding, and BLAKE3-LtHash logic
//! live in `#![forbid(unsafe_code)]` sibling modules.

pub mod core_types;
pub mod lthash;
pub mod verifier;
pub mod vm;

use std::cell::RefCell;

use core_types::{
    ByteReader, ByteWriter, TypedSsaFunction, decode_ssa_function, encode_decoded_slot_frame,
    read_binary_tuple_slot,
};
use lthash::{LtHash, blake3_hash};
use verifier::verify_ssa_function;
use vm::{decode_and_execute_cached, encode_vm_execution_output};

struct WasmArena {
    input_buf: Vec<u8>,
    output_buf: Vec<u8>,
    lthashes: Vec<Option<LtHash>>,
    func_cache: Vec<(Vec<u8>, TypedSsaFunction)>,
}

impl WasmArena {
    fn new() -> Self {
        Self {
            input_buf: Vec::new(),
            output_buf: Vec::new(),
            lthashes: Vec::new(),
            func_cache: Vec::new(),
        }
    }
}

std::thread_local! {
    static ARENA: RefCell<WasmArena> = RefCell::new(WasmArena::new());
}

#[inline(never)]
fn write_error_frame(buf: &mut Vec<u8>, code: &str, message: &str) {
    let mut w = ByteWriter::new();
    w.write_u8(0);
    w.write_str(code);
    w.write_str(message);
    *buf = w.into_vec();
}

#[inline(never)]
fn write_exec_error_frame(buf: &mut Vec<u8>, fuel: u32, code: &str, message: &str) {
    let mut w = ByteWriter::new();
    w.write_u8(0);
    w.write_u32(fuel);
    w.write_str(code);
    w.write_str(message);
    *buf = w.into_vec();
}

#[unsafe(no_mangle)]
pub extern "C" fn alloc_input(len: u32) -> u32 {
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        arena.input_buf.resize(len as usize, 0);
        arena.input_buf.as_ptr() as u32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn output_ptr() -> u32 {
    ARENA.with(|cell| {
        let Ok(arena) = cell.try_borrow() else {
            return 0;
        };
        arena.output_buf.as_ptr() as u32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn output_len() -> u32 {
    ARENA.with(|cell| {
        let Ok(arena) = cell.try_borrow() else {
            return 0;
        };
        arena.output_buf.len() as u32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_verify_function() -> u32 {
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        let mut reader = ByteReader::new(&arena.input_buf);
        match decode_ssa_function(&mut reader) {
            Err(err) => {
                write_error_frame(&mut arena.output_buf, "CodecError", err.message());
                0
            }
            Ok(func) => match verify_ssa_function(&func) {
                Ok(()) => {
                    arena.output_buf = vec![1];
                    1
                }
                Err(verr) => {
                    write_error_frame(&mut arena.output_buf, verr.code, verr.message);
                    0
                }
            },
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_execute_function() -> u32 {
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        let WasmArena {
            input_buf,
            output_buf,
            func_cache,
            ..
        } = &mut *arena;
        match decode_and_execute_cached(input_buf, func_cache) {
            Err(err) => {
                write_exec_error_frame(output_buf, 0, "CodecError", err.message());
            }
            Ok(output) => match encode_vm_execution_output(&output) {
                Ok(encoded) => *output_buf = encoded,
                Err(err) => {
                    write_exec_error_frame(
                        output_buf,
                        output.fuel_used,
                        "CodecError",
                        err.message(),
                    );
                }
            },
        }
        arena.output_buf.len() as u32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_read_tuple_slot(slot_id: u32) -> u32 {
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        if slot_id > u16::MAX as u32 {
            write_error_frame(&mut arena.output_buf, "SlotOutOfBounds", "slotId > 65535");
            return 0;
        }
        match read_binary_tuple_slot(&arena.input_buf, slot_id as u16) {
            Ok(slot) => {
                arena.output_buf = encode_decoded_slot_frame(&slot);
                1
            }
            Err(err) => {
                write_error_frame(&mut arena.output_buf, "CodecError", err.message());
                0
            }
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_lthash_create() -> u32 {
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        for (idx, slot) in arena.lthashes.iter_mut().enumerate() {
            if slot.is_none() {
                *slot = Some(LtHash::new());
                return (idx + 1) as u32;
            }
        }
        arena.lthashes.push(Some(LtHash::new()));
        arena.lthashes.len() as u32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_lthash_free(handle: u32) -> u32 {
    if handle == 0 {
        return 0;
    }
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        if let Some(slot) = arena.lthashes.get_mut((handle - 1) as usize) {
            *slot = None;
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_lthash_add(handle: u32) -> u32 {
    if handle == 0 {
        return 0;
    }
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        let idx = (handle - 1) as usize;
        let WasmArena {
            input_buf,
            lthashes,
            ..
        } = &mut *arena;
        if let Some(Some(acc)) = lthashes.get_mut(idx) {
            acc.add_element(input_buf);
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_lthash_remove(handle: u32) -> u32 {
    if handle == 0 {
        return 0;
    }
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        let idx = (handle - 1) as usize;
        let WasmArena {
            input_buf,
            lthashes,
            ..
        } = &mut *arena;
        if let Some(Some(acc)) = lthashes.get_mut(idx) {
            acc.remove_element(input_buf);
            1
        } else {
            0
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_lthash_digest(handle: u32) -> u32 {
    if handle == 0 {
        return 0;
    }
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        let idx = (handle - 1) as usize;
        let digest = match arena.lthashes.get(idx) {
            Some(Some(acc)) => acc.digest_bytes(),
            _ => return 0,
        };
        arena.output_buf = digest.to_vec();
        32
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn wasm_blake3_hash() -> u32 {
    ARENA.with(|cell| {
        let Ok(mut arena) = cell.try_borrow_mut() else {
            return 0;
        };
        let digest = blake3_hash(&arena.input_buf);
        arena.output_buf = digest.to_vec();
        32
    })
}
