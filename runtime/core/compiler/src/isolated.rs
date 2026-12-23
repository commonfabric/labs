//! One request per fresh child. A process failure is distinct from a
//! deterministic rejection of the source.

use std::fmt;
use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use crate::{CompileRequest, CompileResponse, WireError, bundle::MAX_FRAME};

#[derive(Debug)]
pub enum Failure {
    Io(io::Error),
    Protocol(WireError),
    Timeout,
    MemoryLimit,
    Crashed(ExitStatus),
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => write!(f, "the child could not be run: {error}"),
            Self::Protocol(error) => write!(f, "the child sent a malformed reply: {error:?}"),
            Self::Timeout => f.write_str("the child passed its deadline"),
            Self::MemoryLimit => f.write_str("the child passed its memory limit"),
            Self::Crashed(status) => write!(f, "the child ended with {status}"),
        }
    }
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Self {
        Self::Io(error)
    }
}

impl From<WireError> for Failure {
    fn from(error: WireError) -> Self {
        Self::Protocol(error)
    }
}

/// Reads one big-endian u32 length and a bounded payload.
pub fn read_frame(mut input: impl Read) -> Result<Vec<u8>, Failure> {
    let mut prefix = [0; 4];
    input.read_exact(&mut prefix)?;
    let len = u32::from_be_bytes(prefix) as usize;
    if len > MAX_FRAME {
        return Err(WireError::TooLarge.into());
    }
    let mut data = vec![0; len];
    input.read_exact(&mut data)?;
    Ok(data)
}

pub fn write_frame(mut output: impl Write, bytes: &[u8]) -> Result<(), Failure> {
    if bytes.len() > MAX_FRAME {
        return Err(WireError::TooLarge.into());
    }
    output.write_all(&(bytes.len() as u32).to_be_bytes())?;
    output.write_all(bytes)?;
    output.flush()?;
    Ok(())
}

/// Selects a trusted compiler executable independently of request contents.
pub struct SubprocessCompiler {
    executable: PathBuf,
    subcommand: Option<&'static str>,
    cpu_seconds: Option<u32>,
}

impl SubprocessCompiler {
    pub fn new(executable: impl Into<PathBuf>) -> Self {
        Self {
            executable: executable.into(),
            subcommand: None,
            cpu_seconds: None,
        }
    }

    /// Names the worker's subcommand in an executable that does more than compile.
    pub fn subcommand(self, name: &'static str) -> Self {
        Self {
            subcommand: Some(name),
            ..self
        }
    }

    /// Has each child limit its own processor time. A signal ends a child that
    /// passes the limit.
    pub fn cpu_seconds(self, seconds: u32) -> Self {
        Self {
            cpu_seconds: Some(seconds),
            ..self
        }
    }

    /// Bounds the child's wall time, heap in bytes and stdout frame. The
    /// deadline also covers a child which never reads its input.
    pub fn compile_isolated(
        &self,
        request: &CompileRequest,
        timeout: Duration,
        memory_limit: usize,
    ) -> Result<CompileResponse, Failure> {
        self.run(request, timeout, memory_limit, false)
    }

    /// Checks the same language fixtures under the worker's resource limits.
    pub fn check_types(
        &self,
        request: &CompileRequest,
        timeout: Duration,
        memory_limit: usize,
    ) -> Result<CompileResponse, Failure> {
        self.run(request, timeout, memory_limit, true)
    }

    fn run(
        &self,
        request: &CompileRequest,
        timeout: Duration,
        memory_limit: usize,
        types_only: bool,
    ) -> Result<CompileResponse, Failure> {
        let start = Instant::now();
        let input = request.encode()?;
        let mut child = Command::new(&self.executable)
            .env_clear()
            .args(self.subcommand)
            .arg(memory_limit.to_string())
            .args(types_only.then_some("--check-types"))
            .args(self.cpu_seconds.map(|n| format!("--cpu-seconds={n}")))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        // Both pipes can block. The deadline owner must retain the child
        // handle until it has killed or reaped the process.
        let result = (|| {
            thread::Builder::new().spawn(move || {
                let _ = write_frame(stdin, &input);
            })?;
            thread::Builder::new().spawn(move || {
                let result = read_frame(&mut stdout).and_then(|frame| {
                    if stdout.read(&mut [0])? != 0 {
                        return Err(WireError::Invalid.into());
                    }
                    Ok(frame)
                });
                let _ = tx.send(result);
            })?;
            let remaining = || timeout.checked_sub(start.elapsed()).ok_or(Failure::Timeout);
            let frame = rx
                .recv_timeout(remaining()?)
                .map_err(|_| Failure::Timeout)?;
            if let Err(Failure::Protocol(error)) = frame {
                return Err(Failure::Protocol(error));
            }
            // A closed stdout does not imply process exit.
            let status = loop {
                let left = remaining()?;
                if let Some(status) = child.try_wait()? {
                    break status;
                }
                thread::park_timeout(left.min(Duration::from_millis(1)));
            };
            if status.code() == Some(75) {
                return Err(Failure::MemoryLimit);
            }
            if !status.success() {
                return Err(Failure::Crashed(status));
            }
            Ok(CompileResponse::decode(&frame?)?)
        })();
        if result.is_err() {
            let _ = child.kill();
        }
        child.wait()?;
        result
    }
}

/// Locates the compiler alongside the native server.
pub fn compile_isolated(
    request: &CompileRequest,
    timeout: Duration,
    memory_limit: usize,
) -> Result<CompileResponse, Failure> {
    let exe = std::env::current_exe()?.with_file_name("commonfabric-compiler");
    SubprocessCompiler::new(exe).compile_isolated(request, timeout, memory_limit)
}
