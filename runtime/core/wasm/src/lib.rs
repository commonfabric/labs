//! Owns the linear-memory buffers for byte calls in one WebAssembly instance.

#![deny(unsafe_code)]
#![forbid(unsafe_op_in_unsafe_fn)]

#[cfg(target_arch = "wasm32")]
mod browser {
    use std::cell::RefCell;

    use commonfabric_core_abi::{Core, MAX_FRAME_BYTES};

    #[derive(Default)]
    struct Instance {
        core: Core,
        input: Option<Box<[u8]>>,
        output: Option<Box<[u8]>>,
    }

    thread_local! {
        static INSTANCE: RefCell<Instance> = RefCell::default();
    }

    /// Reserves a writable input slot and returns its address, or zero.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn alloc(len: u32) -> u32 {
        if len as usize > MAX_FRAME_BYTES {
            return 0;
        }
        INSTANCE.with_borrow_mut(|instance| {
            if instance.input.is_some() || instance.output.is_some() {
                return 0;
            }
            let mut bytes = vec![0; len as usize].into_boxed_slice();
            let address = bytes.as_mut_ptr() as u32;
            instance.input = Some(bytes);
            address
        })
    }

    /// Releases a matching input or reply slot.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn dealloc(address: u32, len: u32) {
        INSTANCE.with_borrow_mut(|instance| {
            if matches_slot(&instance.input, address, len) {
                instance.input = None;
            } else if matches_slot(&instance.output, address, len) {
                instance.output = None;
            }
        });
    }

    /// Clears buffers and installed handles for this instance.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn reset() {
        INSTANCE.with_borrow_mut(|instance| {
            instance.core.reset();
            instance.input = None;
            instance.output = None;
        });
    }

    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn trial_steps() -> u64 {
        commonfabric_core_exec::client::TRIAL_STEPS.load(std::sync::atomic::Ordering::Relaxed)
    }

    /// Installs a plan from the input slot.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn install(address: u32, len: u32) -> u64 {
        exchange(address, len, Core::install)
    }

    /// Evaluates all inputs in the slot against a prepared function.
    #[cfg(feature = "tooling")]
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn evaluate_batch(address: u32, len: u32) -> u64 {
        exchange(address, len, |core, bytes| core.evaluate_batch(bytes))
    }

    /// Evaluates static flow pairs from the input slot.
    #[cfg(feature = "tooling")]
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn check_flows(address: u32, len: u32) -> u64 {
        exchange(address, len, |_, bytes| {
            commonfabric_core_abi::check_flows(bytes)
        })
    }

    /// Dispatches a local operation from the input slot.
    #[cfg(feature = "tooling")]
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn run_operation(address: u32, len: u32) -> u64 {
        exchange(address, len, |_, bytes| {
            commonfabric_core_abi::run_operation(bytes)
        })
    }

    /// Checks an opaque guest's output against its destination.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn guest_can_write(address: u32, len: u32) -> u64 {
        exchange(address, len, Core::guest_can_write)
    }

    /// Stages an authoritative browser delivery.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn deliver(address: u32, len: u32) -> u64 {
        exchange(address, len, Core::deliver)
    }

    /// Submits a gesture with the host's current time.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn submit(address: u32, len: u32) -> u64 {
        exchange(address, len, Core::submit)
    }

    /// Releases staged changes for one animation frame.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn tick(address: u32, len: u32) -> u64 {
        exchange(address, len, Core::tick)
    }

    /// Releases a browser subscription or session.
    #[allow(unsafe_code)]
    #[unsafe(no_mangle)]
    pub extern "C" fn unsubscribe(address: u32, len: u32) -> u64 {
        exchange(address, len, Core::unsubscribe)
    }

    /// Consumes a matching input and publishes one owned reply.
    fn exchange(address: u32, len: u32, run: fn(&mut Core, &[u8]) -> Vec<u8>) -> u64 {
        INSTANCE.with_borrow_mut(|instance| {
            if instance.output.is_some() || !matches_slot(&instance.input, address, len) {
                return 0;
            }
            let Some(input) = instance.input.take() else {
                return 0;
            };
            let output = run(&mut instance.core, &input).into_boxed_slice();
            let packed = ((output.as_ptr() as u64) << 32) | output.len() as u64;
            instance.output = Some(output);
            packed
        })
    }

    fn matches_slot(slot: &Option<Box<[u8]>>, address: u32, len: u32) -> bool {
        slot.as_ref()
            .is_some_and(|bytes| bytes.as_ptr() as u32 == address && bytes.len() == len as usize)
    }
}
