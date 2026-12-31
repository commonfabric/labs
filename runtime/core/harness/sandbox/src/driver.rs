//! One container per call, or an attached container per named terminal.
//! A single owner waits for each launcher and tears down its container.

use std::{
    collections::BTreeMap,
    fs::{self, File},
    path::{Path, PathBuf},
    process::{Output as Status, Stdio},
    sync::Arc,
    time::Duration,
};

use harness_loop::{Canceled, Fault};
use harness_records::{CallContext, EnforcementMode, Label};
use serde_json::Value;
use tempfile::TempDir;
use tokio::{
    process::{Child, Command},
    time::timeout,
};

use super::{
    cfc, fault,
    mounts::Mounts,
    runtime::Runtime,
    tools::{Output, Refusal, Request},
};

const CONTROL: Duration = Duration::from_secs(15);

struct Terminal {
    id: String,
    cwd: String,
    inputs: Label,
    init: Child,
    _bundle: TempDir,
}

pub(super) struct Driver {
    runtime: Arc<Runtime>,
    pub mounts: Mounts,
    mode: EnforcementMode,
    release: Option<Label>,
    scratch: TempDir,
    terminals: BTreeMap<String, Terminal>,
    sequence: u64,
}

/// An exec result is a snapshot. Background processes can still write
/// after it. Pasta also puts init in a private PID namespace.
pub(super) fn terminal_refusal(
    mode: EnforcementMode,
    pasta: bool,
    count: usize,
    exists: bool,
) -> Option<Refusal> {
    if pasta
        || matches!(
            mode,
            EnforcementMode::EnforceExplicit | EnforcementMode::EnforceStrict
        )
    {
        Some(Refusal::Terminal)
    } else if !exists && count >= 8 {
        Some(Refusal::Limit)
    } else {
        None
    }
}

impl Driver {
    pub fn new(
        runtime: Arc<Runtime>,
        mounts: Mounts,
        mode: EnforcementMode,
        work: &Path,
        release: Option<Label>,
    ) -> Result<Self, Fault> {
        let scratch = tempfile::Builder::new()
            .prefix("runsc-")
            .tempdir_in(work)
            .map_err(fault)?;
        for name in ["state", "calls", "bundles"] {
            fs::create_dir(scratch.path().join(name)).map_err(fault)?;
        }
        Ok(Self {
            runtime,
            mounts,
            mode,
            release,
            scratch,
            terminals: BTreeMap::new(),
            sequence: 0,
        })
    }

    fn state(&self) -> PathBuf {
        self.scratch.path().join("state")
    }

    fn directory(&self, parent: &str, prefix: &str) -> Result<TempDir, Fault> {
        tempfile::Builder::new()
            .prefix(prefix)
            .rand_bytes(20)
            .tempdir_in(self.scratch.path().join(parent))
            .map_err(fault)
    }

    async fn control(&self, args: &[&str]) -> Result<Status, Fault> {
        let mut command = Command::new(&self.runtime.binary);
        self.runtime.flags(&mut command, &self.state());
        timeout(
            CONTROL,
            command
                .kill_on_drop(true)
                .args(args)
                .stdin(Stdio::null())
                .output(),
        )
        .await
        .map_err(fault)?
        .map_err(fault)
    }

    /// Forced deletion is idempotent. A still registered container also
    /// gets a kill of every process, followed by a second deletion.
    async fn destroy(&self, id: &str) -> Result<(), Fault> {
        for _ in 0..2 {
            self.control(&["delete", "--force", id]).await?;
            if !self.control(&["state", id]).await?.status.success() {
                return Ok(());
            }
            self.control(&["kill", "--all", id, "KILL"]).await?;
        }
        Err(fault("The sandbox container is still registered."))
    }

    async fn stop(&self, mut terminal: Terminal) -> Result<(), Fault> {
        drop(terminal.init.stdin.take());
        let deleted = self.destroy(&terminal.id).await;
        terminal.init.kill().await.map_err(fault)?;
        deleted
    }

    pub async fn close(&mut self) {
        for terminal in std::mem::take(&mut self.terminals).into_values() {
            if let Err(error) = self.stop(terminal).await {
                eprintln!("Sandbox teardown failed: {:?}", error.detail);
            }
        }
    }

    /// An attached init holds stdin until close. State is the readiness
    /// interface of runsc. It offers no notification on this transition.
    async fn start(&self, stop: &Canceled) -> Result<Terminal, Fault> {
        let bundle = self.directory("bundles", "s-")?;
        let id = identifier(&bundle);
        self.runtime
            .bundle(
                bundle.path(),
                self.mounts.binds()?,
                &self.mounts.cwd,
                &[
                    "/bin/sh".into(),
                    "-c".into(),
                    "while read -r _; do :; done".into(),
                ],
            )
            .map_err(fault)?;
        let mut command = Command::new(&self.runtime.binary);
        self.runtime.flags(&mut command, &self.state());
        let init = command
            .args(["run", "--bundle"])
            .arg(bundle.path())
            .arg(&id)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .kill_on_drop(true)
            .spawn()
            .map_err(fault)?;
        let mut terminal = Terminal {
            id,
            cwd: self.mounts.cwd.clone(),
            inputs: Default::default(),
            init,
            _bundle: bundle,
        };
        let ready = async {
            loop {
                if terminal.init.try_wait().map_err(fault)?.is_some() {
                    return Err(fault("Terminal init exited."));
                }
                let state = self.control(&["state", &terminal.id]).await?;
                if state.status.success()
                    && serde_json::from_slice::<Value>(&state.stdout)
                        .is_ok_and(|v| v["status"] == "running")
                {
                    return Ok(());
                }
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
        };
        let result = tokio::select! {
            () = stop.canceled() => Err(fault("Terminal start canceled.")),
            result = timeout(CONTROL,ready) => result.map_err(fault).and_then(|r|r),
        };
        if let Err(error) = result {
            self.stop(terminal).await?;
            return Err(error);
        }
        Ok(terminal)
    }

    /// No user command ever reaches the host shell. It only duplicates
    /// the two private files onto the descriptor numbers runsc expects.
    async fn launch(
        &self,
        dir: &Path,
        id: &str,
        request: &Request,
        cwd: &str,
        stop: &Canceled,
    ) -> Result<Output, Fault> {
        let context = dir.join("cfc-invocation-context.json");
        let record = dir.join("cfc-result.json");
        let stdin = dir.join("stdin");
        let stdout = dir.join("stdout");
        let stderr = dir.join("stderr");
        fs::write(&stdin, &request.stdin).map_err(fault)?;
        let exec = request.terminal.is_some();
        let pasta = self.runtime.pasta.is_some();
        let mut command = self.runtime.launcher(dir);
        command
            .args([
                "-c",
                if pasta {
                    r#"printf '%s\n' "$0" >&2; exec 3<"$1" 4>"$2"; shift 2; exec "$@""#
                } else {
                    r#"exec 3<"$1" 4>"$2"; shift 2; exec "$@""#
                },
                id,
            ])
            .arg(context)
            .arg(&record)
            .arg(&self.runtime.binary);
        let state = if pasta {
            self.state().join(id)
        } else {
            self.state()
        };
        self.runtime.flags(&mut command, &state);
        command.arg(if exec { "exec" } else { "run" }).args([
            "--cfc-invocation-context-fd",
            "3",
            "--cfc-result-fd",
            "4",
        ]);
        if exec {
            command.args(["--cwd", cwd, id]).args(&request.args);
        } else {
            command.arg("--bundle").arg(dir).arg(id);
        }
        if stop.is_canceled() {
            return Err(fault("Sandbox call canceled."));
        }
        let mut child = command
            .stdin(File::open(stdin).map_err(fault)?)
            .stdout(File::create(&stdout).map_err(fault)?)
            .stderr(File::create(&stderr).map_err(fault)?)
            .kill_on_drop(true)
            .spawn()
            .map_err(fault)?;
        let status = tokio::select! {
            biased;
            result = child.wait() => result.map_err(fault)?,
            () = stop.canceled() => {
                child.kill().await.map_err(fault)?;
                return Err(fault("Sandbox call canceled."));
            }
        };
        let mut errors = fs::read(stderr).map_err(fault)?;
        if pasta {
            let mark = format!("{id}\n");
            let at = errors
                .windows(mark.len())
                .position(|b| b == mark.as_bytes())
                .ok_or_else(|| fault("The network helper did not start runsc."))?;
            errors.drain(..at + mark.len());
        }
        let label = fs::read(&record)
            .ok()
            .and_then(|bytes| cfc::result(&bytes, id));
        if !status.success() && label.is_none() && matches!(status.code(), None | Some(125..=128)) {
            if exec {
                return Err(fault("Missing terminal attestation."));
            }
            return Err(fault(
                String::from_utf8_lossy(&errors)
                    .chars()
                    .take(1024)
                    .collect::<String>(),
            ));
        }
        Ok(Output {
            code: status.code().unwrap_or(128),
            stdout: fs::read(stdout).map_err(fault)?,
            stderr: errors,
            label,
        })
    }

    pub async fn run(
        &mut self,
        mut request: Request,
        call: CallContext,
        tool: &str,
        stop: &Canceled,
    ) -> Result<Result<Output, Refusal>, Fault> {
        // Mounts and earlier terminal inputs are known only here. Check the
        // complete label before starting a container or modifying its state.
        if let Some(terminal) = request
            .terminal
            .as_ref()
            .and_then(|name| self.terminals.get(name))
        {
            harness_loop::include_inputs(&mut request.label, &terminal.inputs);
        }
        if !cfc::admits(&request.label, &call.ceiling, self.release.as_ref()) {
            return Ok(Err(Refusal::Label));
        }
        self.sequence += 1;
        let (dir, id, cwd) = if let Some(name) = &request.terminal {
            let exists = self.terminals.contains_key(name);
            if let Some(reason) = terminal_refusal(
                self.mode,
                self.runtime.pasta.is_some(),
                self.terminals.len(),
                exists,
            ) {
                return Ok(Err(reason));
            }
            if !exists {
                let terminal = self.start(stop).await?;
                self.terminals.insert(name.clone(), terminal);
            }
            let directory = self.directory("calls", "x-")?;
            let terminal = self.terminals.get_mut(name).unwrap();
            harness_loop::include_inputs(&mut terminal.inputs, &request.label);
            (directory, terminal.id.clone(), terminal.cwd.clone())
        } else {
            let dir = self.directory("bundles", "c-")?;
            self.runtime
                .bundle(
                    dir.path(),
                    self.mounts.binds()?,
                    &self.mounts.cwd,
                    &request.args,
                )
                .map_err(fault)?;
            let id = identifier(&dir);
            (dir, id, self.mounts.cwd.clone())
        };
        let context = cfc::context(&call, tool, &cwd, self.mode, self.sequence, &request.label);
        fs::write(
            dir.path().join("cfc-invocation-context.json"),
            serde_json::to_vec_pretty(&context).map_err(fault)?,
        )
        .map_err(fault)?;
        let mut result = self.launch(dir.path(), &id, &request, &cwd, stop).await;
        if let Ok(output) = &mut result {
            output.label = cfc::observation(
                output.label.take(),
                &request.label,
                request.terminal.is_some(),
            );
        }
        if let Some(ref name) = request.terminal {
            if let Ok(output) = &mut result
                && output.label.is_some()
                && !stop.is_canceled()
            {
                if let Some(cwd) = output.take_cwd() {
                    self.terminals.get_mut(name).unwrap().cwd = cwd;
                }
            } else if let Some(terminal) = self.terminals.remove(name) {
                self.stop(terminal).await?;
            }
        } else if self.runtime.pasta.is_none() {
            self.destroy(&id).await?;
        } else if self.state().join(&id).exists() {
            // Only pasta's own namespace understands the pids in this root.
            fs::remove_dir_all(self.state().join(id)).map_err(fault)?;
        }
        // Even a diagnostic session must not publish bytes or a file
        // from a persistent guest without its public attestation.
        if request.terminal.is_some() && result.as_ref().is_ok_and(|out| out.label.is_none()) {
            return Ok(Err(Refusal::Attestation));
        }
        result.map(Ok)
    }
}

fn identifier(dir: &TempDir) -> String {
    dir.path().file_name().unwrap().to_str().unwrap().to_owned()
}
