//! Child-only resource limits. The compiler library never changes the
//! allocator, signal handlers or permissions of its caller.

use std::alloc::{GlobalAlloc, Layout, System};
use std::sync::atomic::{AtomicUsize, Ordering};

#[global_allocator]
static ALLOCATOR: CappedHeap = CappedHeap;
struct CappedHeap;
static USED: AtomicUsize = AtomicUsize::new(0);
static LIMIT: AtomicUsize = AtomicUsize::new(usize::MAX);

fn exhausted() -> ! {
    // An allocation failure must exit without allocating or unwinding.
    unsafe { libc::_exit(75) }
}

// SAFETY: All layouts and pointers are passed unchanged to the system
// allocator. Allocation and deallocation charge the same requested size.
unsafe impl GlobalAlloc for CappedHeap {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let limit = LIMIT.load(Ordering::Relaxed);
        let used = USED.fetch_add(layout.size(), Ordering::Relaxed);
        if layout.size() > limit.saturating_sub(used) {
            exhausted();
        }
        let ptr = unsafe { System.alloc(layout) };
        if ptr.is_null() {
            exhausted();
        }
        ptr
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        unsafe { System.dealloc(ptr, layout) };
        USED.fetch_sub(layout.size(), Ordering::Relaxed);
    }
}

pub fn enter(limit: usize) {
    LIMIT.store(limit, Ordering::Relaxed);
    if USED.load(Ordering::Relaxed) > limit {
        exhausted();
    }
    if !restrict() {
        std::process::exit(74);
    }
}

#[cfg(target_os = "macos")]
fn restrict() -> bool {
    unsafe extern "C" {
        static kSBXProfilePureComputation: libc::c_char;
        fn sandbox_init(
            profile: *const libc::c_char,
            flags: u64,
            error: *mut *mut libc::c_char,
        ) -> libc::c_int;
    }
    // SAFETY: Before any compiler threads start, list this child's own
    // descriptors in an aligned buffer and close any inherited non-stdio
    // descriptors. A full buffer could hide descriptors, so fail closed.
    unsafe {
        let mut fds = [libc::proc_fdinfo {
            proc_fd: 0,
            proc_fdtype: 0,
        }; 256];
        let capacity = size_of_val(&fds) as i32;
        let bytes = libc::proc_pidinfo(
            libc::getpid(),
            libc::PROC_PIDLISTFDS,
            0,
            fds.as_mut_ptr().cast(),
            capacity,
        );
        if bytes <= 0 || bytes >= capacity {
            return false;
        }
        for fd in &fds[..bytes as usize / size_of::<libc::proc_fdinfo>()] {
            if fd.proc_fd > 2 && libc::close(fd.proc_fd) != 0 {
                return false;
            }
        }
    }
    // SAFETY: The named profile is a static system string. The optional
    // diagnostic is discarded on immediate process exit.
    unsafe {
        sandbox_init(
            &raw const kSBXProfilePureComputation,
            1,
            std::ptr::null_mut(),
        ) == 0
    }
}

#[cfg(target_os = "linux")]
fn restrict() -> bool {
    // SAFETY: This is the single-threaded startup of the dedicated child.
    // The first three descriptors are the entire transport.
    if unsafe { libc::syscall(libc::SYS_close_range, 3u32, u32::MAX, 0u32) } != 0 {
        return false;
    }
    // The child needs anonymous memory, thread support, and its existing
    // pipes. No path or socket operations are admitted after startup.
    let allow = [
        libc::SYS_read,
        libc::SYS_write,
        libc::SYS_close,
        libc::SYS_fstat,
        libc::SYS_readv,
        libc::SYS_writev,
        libc::SYS_lseek,
        libc::SYS_fcntl,
        libc::SYS_mmap,
        libc::SYS_munmap,
        libc::SYS_mremap,
        libc::SYS_brk,
        libc::SYS_mprotect,
        libc::SYS_madvise,
        libc::SYS_futex,
        libc::SYS_sched_yield,
        libc::SYS_rt_sigaction,
        libc::SYS_rt_sigprocmask,
        libc::SYS_rt_sigreturn,
        libc::SYS_sigaltstack,
        libc::SYS_set_robust_list,
        libc::SYS_rseq,
        libc::SYS_getrandom,
        libc::SYS_gettid,
        libc::SYS_getpid,
        libc::SYS_getuid,
        libc::SYS_clone,
        libc::SYS_clone3,
        libc::SYS_exit,
        libc::SYS_exit_group,
    ];
    let instruction = |code: u32, jf, k| libc::sock_filter {
        code: code as u16,
        jt: 0,
        jf,
        k,
    };
    let mut filter = vec![instruction(
        libc::BPF_LD | libc::BPF_W | libc::BPF_ABS,
        0,
        0,
    )];
    for syscall in allow {
        filter.push(instruction(
            libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K,
            1,
            syscall as u32,
        ));
        filter.push(instruction(
            libc::BPF_RET | libc::BPF_K,
            0,
            libc::SECCOMP_RET_ALLOW,
        ));
    }
    filter.push(instruction(
        libc::BPF_RET | libc::BPF_K,
        0,
        libc::SECCOMP_RET_ERRNO | libc::EPERM as u32,
    ));
    let program = libc::sock_fprog {
        len: filter.len() as u16,
        filter: filter.as_mut_ptr(),
    };
    // SAFETY: The kernel copies the live filter array during the call.
    unsafe {
        libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) == 0
            && libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) == 0
    }
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn restrict() -> bool {
    false
}
