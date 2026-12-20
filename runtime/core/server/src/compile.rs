//! Compiles authenticated source on a fixed pool independent of space turns.
//! Each job owns a private reply channel, including for diagnostics.

use std::{
    collections::{HashMap, VecDeque},
    panic::catch_unwind,
    path::PathBuf,
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, Limits, LockMode, PlanLock, SubprocessCompiler,
    compile_in_process, isolated::Failure,
};
use commonfabric_core_store::events::PrincipalId;
use serde::{Deserialize, Serialize};
use tokio::sync::oneshot;

use crate::HostResult;

const MINUTE: Duration = Duration::from_secs(60);
const STACK_BYTES: usize = 2 << 20;
const MAX_FRAME: usize = 16 << 20;

/// In-process compilation trusts the parser with the server process.
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum CompileMode {
    #[default]
    Isolated,
    InProcess,
}

/// Server-wide ceilings. A request can lower any compiler count.
#[derive(Clone, Debug, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct CompileConfig {
    pub mode: CompileMode,
    pub workers: usize,
    pub queue_capacity: usize,
    pub queued_per_principal: usize,
    pub per_minute: usize,
    pub max_frame_bytes: usize,
    pub max_module_bytes: usize,
    pub limits: Limits,
    pub timeout_ms: u64,
    pub cpu_seconds: u32,
    pub memory_bytes: usize,
    /// An explicit executable takes the standalone framed compiler arguments.
    pub executable: Option<PathBuf>,
}

impl Default for CompileConfig {
    fn default() -> Self {
        Self {
            mode: CompileMode::Isolated,
            workers: 2,
            queue_capacity: 16,
            queued_per_principal: 4,
            per_minute: 30,
            max_frame_bytes: MAX_FRAME,
            max_module_bytes: 64 << 10,
            limits: Limits::default(),
            timeout_ms: 10_000,
            cpu_seconds: 10,
            memory_bytes: 256 << 20,
            executable: None,
        }
    }
}

/// Admission and host failures are separate from compiler diagnostics.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "error", rename_all = "snake_case")]
pub enum CompileError {
    Forbidden,
    Busy { retry_after_ms: u64 },
    InvalidRequest,
    SizeLimit,
    Timeout,
    MemoryLimit,
    CompilerFailed,
}

impl CompileError {
    const BUSY: Self = Self::Busy {
        retry_after_ms: 100,
    };
}

pub type CompileResult = Result<Vec<u8>, CompileError>;

struct Job {
    principal: PrincipalId,
    run: Box<dyn FnOnce(&Shared) + Send>,
}

#[derive(Default)]
struct Quota {
    queued: usize,
    arrivals: VecDeque<Instant>,
}

impl Quota {
    fn check(&mut self, config: &CompileConfig, now: Instant) -> Result<(), CompileError> {
        while self
            .arrivals
            .front()
            .is_some_and(|t| now.duration_since(*t) >= MINUTE)
        {
            self.arrivals.pop_front();
        }
        if self.arrivals.len() >= config.per_minute {
            let remaining = MINUTE - now.duration_since(self.arrivals[0]);
            return Err(CompileError::Busy {
                retry_after_ms: remaining.as_nanos().div_ceil(1_000_000) as u64,
            });
        }
        if self.queued >= config.queued_per_principal {
            return Err(CompileError::BUSY);
        }

        Ok(())
    }
}

struct Queue {
    quotas: HashMap<PrincipalId, Quota>,
    jobs: VecDeque<Job>,
    stopping: bool,
}

impl Queue {
    fn capacity(
        &mut self,
        principal: PrincipalId,
        config: &CompileConfig,
        now: Instant,
    ) -> Result<&mut Quota, CompileError> {
        // Only authenticated callers reach the pool. Bound recent identities
        // independently of the job queue, retaining every live rate window.
        const TRACKED: usize = 4096;
        if self.quotas.len() >= TRACKED && !self.quotas.contains_key(&principal) {
            self.quotas.retain(|_, q| {
                q.queued != 0
                    || q.arrivals
                        .back()
                        .is_some_and(|t| now.duration_since(*t) < MINUTE)
            });
            if self.quotas.len() >= TRACKED {
                return Err(CompileError::BUSY);
            }
        }
        let quota = self.quotas.entry(principal).or_default();
        quota.check(config, now)?;
        if self.jobs.len() >= config.queue_capacity {
            return Err(CompileError::BUSY);
        }
        Ok(quota)
    }
}

struct Shared {
    config: CompileConfig,
    child: Option<ChildCompiler>,
    queue: Mutex<Queue>,
    ready: Condvar,
}

/// The compiler client owns both pipes, the wall deadline, kill and reap.
/// A private launcher sets the CPU limit and replaces itself in the same
/// process. Only the integer ceiling enters the script.
struct ChildCompiler {
    compiler: SubprocessCompiler,
    _directory: tempfile::TempDir,
}

impl ChildCompiler {
    #[cfg(unix)]
    fn new(config: &CompileConfig) -> HostResult<Self> {
        use std::{
            fs,
            os::unix::fs::{PermissionsExt, symlink},
        };

        let (binary, command) = match &config.executable {
            Some(path) => (std::path::absolute(path)?, ""),
            None => {
                let exe = std::env::current_exe()?;
                if exe
                    .file_name()
                    .is_some_and(|s| s == "commonfabric-row-server")
                {
                    (exe.with_file_name("commonfabric-compiler"), "")
                } else {
                    (exe, "compile-worker ")
                }
            }
        };
        let dir = tempfile::Builder::new()
            .permissions(fs::Permissions::from_mode(0o700))
            .tempdir()?;
        symlink(binary, dir.path().join("compiler"))?;
        let launcher = dir.path().join("launch");
        fs::write(
            &launcher,
            format!(
                "#!/bin/sh\nulimit -t {} || exit 74\nexec /usr/bin/env -i \"${{0%/*}}/compiler\" {command}\"$@\"\n",
                config.cpu_seconds,
            ),
        )?;
        fs::set_permissions(&launcher, fs::Permissions::from_mode(0o700))?;
        Ok(Self {
            compiler: SubprocessCompiler::new(launcher),
            _directory: dir,
        })
    }

    #[cfg(not(unix))]
    fn new(_: &CompileConfig) -> HostResult<Self> {
        Err("Compiler isolation unavailable on this platform".into())
    }
}

/// One bounded FIFO for all authenticated principals on a server.
pub struct CompilePool {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl CompilePool {
    /// Starts a fixed set of workers with per-caller quotas.
    pub fn new(config: CompileConfig) -> HostResult<Self> {
        if config.workers == 0
            || config.queue_capacity == 0
            || config.queued_per_principal == 0
            || config.per_minute == 0
            || !(1..=MAX_FRAME).contains(&config.max_frame_bytes)
            || !(1..=64 << 10).contains(&config.max_module_bytes)
            || config.timeout_ms == 0
            || config.cpu_seconds == 0
            || config.memory_bytes == 0
        {
            return Err("Invalid compiler limits".into());
        }
        let child = match config.mode {
            CompileMode::Isolated => Some(ChildCompiler::new(&config)?),
            CompileMode::InProcess => None,
        };
        let shared = Arc::new(Shared {
            child,
            config,
            queue: Mutex::new(Queue {
                quotas: Default::default(),
                jobs: VecDeque::new(),
                stopping: false,
            }),
            ready: Condvar::new(),
        });
        let mut pool = Self {
            shared,
            workers: Vec::new(),
        };
        for _ in 0..pool.shared.config.workers {
            let worker = pool.shared.clone();
            pool.workers.push(
                thread::Builder::new()
                    .name("row-compile".into())
                    .stack_size(STACK_BYTES)
                    .spawn(move || worker.run())?,
            );
        }
        Ok(pool)
    }

    /// Checks the canonical request and admits it without waiting for capacity.
    /// The transport supplies the principal from its authenticated session.
    pub fn submit(
        &self,
        principal: PrincipalId,
        frame: &[u8],
    ) -> Result<oneshot::Receiver<CompileResult>, CompileError> {
        self.submit_with(principal, frame, false, |_, response| {
            response.encode().map_err(|_| CompileError::CompilerFailed)
        })
    }

    /// Finishes the compiler result on its worker under the same admission
    /// and cancellation rules as the standalone compile endpoint.
    pub(crate) fn submit_with<T: Send + 'static>(
        &self,
        principal: PrincipalId,
        frame: &[u8],
        save: bool,
        finish: impl FnOnce(CompileRequest, CompileResponse) -> Result<T, CompileError> + Send + 'static,
    ) -> Result<oneshot::Receiver<Result<T, CompileError>>, CompileError> {
        let config = &self.shared.config;
        // Reject a busy sender before decoding another frame. Recheck
        // under the enqueue lock because other sessions share its quota.
        self.shared.queue.lock().expect("compile queue").capacity(
            principal,
            config,
            Instant::now(),
        )?;
        let mut request = config.request(frame)?;
        // Only a save mints a lineage. Update fills the fresh lock with
        // declarations while keeping the server's random namespace.
        if save && request.lock_mode == LockMode::Init && request.lock.is_none() {
            let mut seed = [0; 32];
            getrandom::fill(&mut seed).map_err(|_| CompileError::CompilerFailed)?;
            request.lock = Some(
                PlanLock::new(crate::auth::hex(&seed)).map_err(|_| CompileError::CompilerFailed)?,
            );
            request.lock_mode = LockMode::Update;
        }
        let (reply, receiver) = oneshot::channel();
        let mut queue = self.shared.queue.lock().expect("compile queue");
        let now = Instant::now();
        let quota = queue.capacity(principal, config, now)?;
        quota.arrivals.push_back(now);
        quota.queued += 1;
        queue.jobs.push_back(Job {
            principal,
            run: Box::new(move |worker| {
                if !reply.is_closed() {
                    let result = catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let response = worker.compile(&request)?;
                        finish(request, response)
                    }))
                    .unwrap_or(Err(CompileError::CompilerFailed));
                    let _ = reply.send(result);
                }
            }),
        });
        self.shared.ready.notify_one();
        Ok(receiver)
    }

    pub fn queued(&self) -> usize {
        self.shared.queue.lock().expect("compile queue").jobs.len()
    }
}

impl Drop for CompilePool {
    fn drop(&mut self) {
        let mut queue = self.shared.queue.lock().expect("compile queue");
        queue.stopping = true;
        queue.jobs.clear();
        drop(queue);
        self.shared.ready.notify_all();
        for worker in self.workers.drain(..) {
            worker.join().expect("compile worker");
        }
    }
}

impl CompileConfig {
    fn request(&self, frame: &[u8]) -> Result<CompileRequest, CompileError> {
        if frame.len() > self.max_frame_bytes {
            return Err(CompileError::SizeLimit);
        }
        let mut request =
            CompileRequest::decode(frame).map_err(|_| CompileError::InvalidRequest)?;
        let limits = &mut request.limits;
        limits.max_modules = limits.max_modules.min(self.limits.max_modules).min(4096);
        limits.max_total_bytes = limits
            .max_total_bytes
            .min(self.limits.max_total_bytes)
            .min(4 << 20);
        limits.max_nesting_depth = limits.max_nesting_depth.min(self.limits.max_nesting_depth);
        limits.work_budget = limits.work_budget.min(self.limits.work_budget);
        if request.modules.len() > limits.max_modules {
            return Err(CompileError::SizeLimit);
        }
        let mut remaining = limits.max_total_bytes;
        for (path, text) in &request.modules {
            if (path.ends_with(".ts") || path.ends_with(".tsx"))
                && text.len() > self.max_module_bytes
            {
                return Err(CompileError::SizeLimit);
            }
            let bytes = commonfabric_core_ir::bundle::source_bytes(path, text)
                .map_err(|_| CompileError::InvalidRequest)?;
            remaining = remaining
                .checked_sub(bytes.len())
                .ok_or(CompileError::SizeLimit)?;
        }
        // The compiler's token scan enforces nesting before parsing in both modes.
        Ok(request)
    }
}

impl Shared {
    fn run(&self) {
        loop {
            let job = {
                let mut queue = self.queue.lock().expect("compile queue");
                while queue.jobs.is_empty() && !queue.stopping {
                    queue = self.ready.wait(queue).expect("compile queue");
                }
                let Some(job) = queue.jobs.pop_front() else {
                    return;
                };
                queue.quotas.get_mut(&job.principal).unwrap().queued -= 1;
                job
            };
            (job.run)(self);
        }
    }

    fn compile(&self, request: &CompileRequest) -> Result<CompileResponse, CompileError> {
        let response = match &self.child {
            Some(child) => child
                .compiler
                .compile_isolated(
                    request,
                    Duration::from_millis(self.config.timeout_ms),
                    self.config.memory_bytes,
                )
                .map_err(|failure| match failure {
                    Failure::Timeout => CompileError::Timeout,
                    Failure::MemoryLimit => CompileError::MemoryLimit,
                    _ => CompileError::CompilerFailed,
                })?,
            None => compile_in_process(request),
        };
        Ok(response)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_admission_expires_after_its_own_minute() {
        let config = CompileConfig {
            per_minute: 2,
            ..Default::default()
        };
        let start = Instant::now();
        let second = start + Duration::from_secs(45);
        let mut quota = Quota {
            arrivals: [start, second].into(),
            queued: 0,
        };
        assert_eq!(
            quota.check(&config, second),
            Err(CompileError::Busy {
                retry_after_ms: 15_000
            })
        );
        quota.check(&config, start + MINUTE).unwrap();
        assert_eq!(quota.arrivals, [second]);
    }
}
