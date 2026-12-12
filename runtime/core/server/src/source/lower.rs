//! Runs the trusted TypeScript lowering stage on a compile worker.

use std::{io::Seek, path::Path, process::Stdio, time::Duration};

use commonfabric_core_compiler::{Analysis, CompileRequest, Diagnostic, PlanLock, emit::Artifact};
use commonfabric_core_ir::plan::{decode_executable, executable_hash};
use tokio::{io::AsyncReadExt, process::Command, runtime::Handle, time::timeout};

use super::PlanEmitter;
use crate::{HostResult, compile::CompileConfig, protocol::MAX_FRAME_BYTES};

pub(crate) struct Lowerer {
    runtime: Handle,
    timeout: Duration,
    heap_mb: usize,
}

impl Lowerer {
    pub fn new(config: &CompileConfig) -> Self {
        Self {
            runtime: Handle::current(),
            timeout: Duration::from_millis(config.timeout_ms),
            heap_mb: (config.memory_bytes >> 20).max(1),
        }
    }

    /// The compiler receives a private input file on stdin. Only its pinned
    /// declaration libraries require filesystem access.
    async fn lower(&self, request: &CompileRequest) -> HostResult<Vec<u8>> {
        let mut input = tempfile::tempfile()?;
        serde_json::to_writer(&mut input, request)?;
        input.rewind()?;
        let mut child = Command::new("deno")
            .current_dir(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../.."))
            .args([
                "run",
                "--cached-only",
                "--frozen",
                "--no-prompt",
                "--allow-read=base/pattern-language,base/static/assets/types",
                "--allow-env=TSC_*,NODE_INSPECTOR_IPC,VSCODE_INSPECTOR_OPTIONS,NODE_ENV",
            ])
            .arg(format!("--v8-flags=--max-old-space-size={}", self.heap_mb))
            .arg("runtime/core/server/src/source/lower.ts")
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()?;
        let mut bytes = Vec::new();
        child
            .stdout
            .take()
            .unwrap()
            .take(MAX_FRAME_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .await?;
        if bytes.len() > MAX_FRAME_BYTES || !child.wait().await?.success() {
            return Err("Lowering failed".into());
        }
        Ok(bytes)
    }

    fn output(
        &self,
        request: &CompileRequest,
    ) -> HostResult<Result<(Artifact, PlanLock), Vec<Diagnostic>>> {
        let output = self
            .runtime
            .block_on(async { timeout(self.timeout, self.lower(request)).await })??;
        let newline = output
            .iter()
            .position(|&b| b == b'\n')
            .ok_or("Missing lowering result")?;
        let header = &output[..newline];
        let bytes = output[newline + 1..].to_vec();
        if bytes.is_empty() {
            return Ok(Err(serde_json::from_slice(header)?));
        }
        let lock = PlanLock::parse(&serde_json::from_slice::<String>(header)?)
            .map_err(|_| "Invalid emitted lock")?;
        let hash = executable_hash(&decode_executable(&bytes)?)?;
        Ok(Ok((Artifact { bytes, hash }, lock)))
    }
}

impl PlanEmitter for Lowerer {
    fn version(&self) -> &str {
        "pattern-compiler"
    }

    fn emit(
        &self,
        request: &CompileRequest,
        _: &str,
        _: &Analysis,
    ) -> Result<(Artifact, PlanLock), Vec<Diagnostic>> {
        self.output(request).unwrap_or_else(|_| Err(Vec::new()))
    }
}
