//! Exchanges one request and reply at a time with a WebAssembly host.

#![deny(unsafe_code)]

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::RefCell;

    #[cfg(feature = "engine")]
    use commonfabric_core_engine::CompiledPlan;
    #[cfg(feature = "engine")]
    use serde_json::{Value, json};

    thread_local! {
        static INPUT: RefCell<Option<Box<[u8]>>> = const { RefCell::new(None) };
        #[cfg(feature = "engine")]
        static PLAN: RefCell<Option<CompiledPlan>> = const { RefCell::new(None) };
        static OUTPUT: RefCell<Option<Box<[u8]>>> = const { RefCell::new(None) };
    }

    /// Reserves an input buffer and returns its address, or zero if unavailable.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn alloc(len: u32) -> u32 {
        const MAX_REQUEST: u32 = 32 * 1024 * 1024;
        if len == 0 || len > MAX_REQUEST {
            return 0;
        }
        INPUT.with_borrow_mut(|slot| {
            if slot.is_some() {
                return 0;
            }
            let mut buffer = vec![0; len as usize].into_boxed_slice();
            let address = buffer.as_mut_ptr() as u32;
            *slot = Some(buffer);
            address
        })
    }

    /// Consumes the matching input buffer and returns the reply address and length.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    #[cfg(feature = "engine")]
    pub extern "C" fn evaluate(address: u32, len: u32) -> u64 {
        exchange(address, len, commonfabric_core_engine::evaluate_json)
    }

    /// Runs the stateless, versioned flow-check entry point.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    #[cfg(feature = "engine")]
    pub extern "C" fn check_flows(address: u32, len: u32) -> u64 {
        exchange(address, len, commonfabric_core_abi::check_flows)
    }

    /// Runs a deterministic collection operation over a bounded local value.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn run_operation(address: u32, len: u32) -> u64 {
        #[cfg(feature = "engine")]
        let execute = commonfabric_core_abi::run_operation;
        #[cfg(all(not(feature = "engine"), feature = "text"))]
        let execute = commonfabric_core_abi::run_text;
        #[cfg(all(not(any(feature = "engine", feature = "text")), feature = "callback"))]
        let execute = commonfabric_core_abi::run_callback;
        #[cfg(not(any(feature = "engine", feature = "text", feature = "callback")))]
        let execute = commonfabric_core_abi::run_search;
        exchange(address, len, execute)
    }

    /// Installs a verified plan in this instance for subsequent prepared requests.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    #[cfg(feature = "engine")]
    pub extern "C" fn install(address: u32, len: u32) -> u64 {
        exchange(address, len, |input| {
            PLAN.with_borrow_mut(|slot| {
                *slot = None;
                let result = serde_json::from_slice(input)
                    .map_err(|error| error.to_string())
                    .and_then(CompiledPlan::compile);
                match result {
                    Ok(plan) => {
                        let all_rows_visible = plan.all_rows_visible();
                        *slot = Some(plan);
                        json!({"ok":true,"allRowsVisible":all_rows_visible})
                    }
                    Err(message) => {
                        json!({"ok":false,"error":{"code":"invalid_plan","message":message}})
                    }
                }
                .to_string()
                .into_bytes()
            })
        })
    }

    /// Evaluates a request against the installed plan.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    #[cfg(feature = "engine")]
    pub extern "C" fn evaluate_prepared(address: u32, len: u32) -> u64 {
        exchange(address, len, |input| {
            PLAN.with_borrow(|plan| {
                let reply = match (plan, serde_json::from_slice::<Value>(input)) {
                    (Some(plan), Ok(request)) => plan.evaluate(request),
                    (_, Err(error)) => json!({"ok":false,"error":{
                        "code":"invalid_request","message":error.to_string()
                    }}),
                    (None, _) => json!({"ok":false,"error":{
                        "code":"invalid_plan","message":"No verified plan is installed"
                    }}),
                };
                reply.to_string().into_bytes()
            })
        })
    }

    fn exchange(address: u32, len: u32, apply: impl FnOnce(&[u8]) -> Vec<u8>) -> u64 {
        OUTPUT.with_borrow_mut(|out| {
            if out.is_some() {
                return 0;
            }
            INPUT.with_borrow_mut(|slot| {
                if !matches_buffer(slot, address, len) {
                    return 0;
                }
                let input = slot.take().expect("matching input buffer");
                let result = apply(&input).into_boxed_slice();
                let packed = ((result.as_ptr() as u64) << 32) | result.len() as u64;
                *out = Some(result);
                packed
            })
        })
    }

    /// Releases a matching input or reply buffer.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn dealloc(address: u32, len: u32) {
        for buffer in [&INPUT, &OUTPUT] {
            buffer.with_borrow_mut(|slot| {
                if matches_buffer(slot, address, len) {
                    *slot = None;
                }
            });
        }
    }

    fn matches_buffer(slot: &Option<Box<[u8]>>, address: u32, len: u32) -> bool {
        slot.as_ref()
            .is_some_and(|buffer| buffer.as_ptr() as u32 == address && buffer.len() == len as usize)
    }
}
