//! Only a local script the operator pinned may run outside the sandbox.
//! The shell receives the verified bytes on stdin and no caller environment.

use harness_loop::Canceled;
use harness_records::{CallId, Class, Timestamp};
use rustix::process::{Pid, Signal, kill_process_group};
use std::{
    collections::BTreeMap,
    process::Stdio,
    sync::{Arc, Mutex},
    time::{Duration, SystemTime, UNIX_EPOCH},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

#[derive(Default, Clone)]
struct Flight {
    stop: Canceled,
    ended: Canceled,
}

struct Guard(Canceled);

impl Drop for Guard {
    fn drop(&mut self) {
        self.0.cancel()
    }
}

#[derive(Default, Clone)]
pub(crate) struct Scripts(Arc<Mutex<BTreeMap<CallId, Flight>>>);

impl Scripts {
    pub async fn cancel(&self, id: Option<&CallId>) {
        let running: Vec<_> = self
            .0
            .lock()
            .unwrap()
            .iter()
            .filter(|(call, _)| id.is_none_or(|id| *call == id))
            .map(|(_, flight)| flight.clone())
            .collect();
        for flight in running {
            flight.stop.cancel();
            flight.ended.canceled().await;
        }
    }

    pub async fn run(
        &self,
        id: CallId,
        canceled: Canceled,
        deadline: Timestamp,
        script: Vec<u8>,
    ) -> Result<String, Class> {
        let flight = Flight::default();
        self.0.lock().unwrap().insert(id.clone(), flight.clone());
        let _guard = Guard(flight.stop.clone());
        let calls = self.clone();
        tokio::spawn(async move {
            let _ended = Guard(flight.ended);
            let result = execute(&script, &flight.stop, &canceled, deadline).await;
            calls.0.lock().unwrap().remove(&id);
            result
        })
        .await
        .map_err(|_| Class::fault())?
    }
}

async fn execute(
    script: &[u8],
    stop: &Canceled,
    canceled: &Canceled,
    deadline: Timestamp,
) -> Result<String, Class> {
    if stop.is_canceled() || canceled.is_canceled() {
        return Err(Class::interrupted());
    }
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let bound = Duration::from_millis(deadline.0)
        .saturating_sub(now)
        .min(Duration::from_secs(60));
    if bound.is_zero() {
        return Err(Class::timeout());
    }
    let cwd = tempfile::tempdir().map_err(|_| Class::fault())?;
    let mut child = Command::new("/bin/bash")
        .args(["--noprofile", "--norc", "-s", "--"])
        .current_dir(cwd.path())
        .env_clear()
        .env("PATH", "/usr/bin:/bin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .process_group(0)
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| Class::fault())?;
    let group = Pid::from_raw(child.id().unwrap() as i32).unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let stdout = child.stdout.take().unwrap();
    let run = async {
        let write = async {
            stdin.write_all(script).await?;
            drop(stdin);
            Ok::<_, std::io::Error>(())
        };
        let read = async {
            let mut bytes = Vec::new();
            stdout.take(65537).read_to_end(&mut bytes).await?;
            if bytes.len() > 65536 {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            Ok(bytes)
        };
        let (_, bytes, status) =
            tokio::try_join!(write, read, child.wait()).map_err(|_| Class::fault())?;
        if !status.success() {
            return Err(Class::fault());
        }
        String::from_utf8(bytes).map_err(|_| Class::fault())
    };
    let result = tokio::select! {
        biased;
        () = stop.canceled() => Err(Class::interrupted()),
        () = canceled.canceled() => Err(Class::interrupted()),
        result = tokio::time::timeout(bound, run) => result.unwrap_or_else(|_| Err(Class::timeout())),
    };
    // A descendant may still own stdout or have closed it and kept running.
    let _ = kill_process_group(group, Signal::KILL);
    child.wait().await.map_err(|_| Class::fault())?;
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn cancellation_reaps_the_host_shell_and_closes_its_pipes() {
        let scripts = Scripts::default();
        let id: CallId = "script".into();
        let temp = tempfile::tempdir().unwrap();
        let ready = temp.path().join("ready");
        assert!(
            std::process::Command::new("mkfifo")
                .arg(&ready)
                .status()
                .unwrap()
                .success()
        );
        assert!(
            std::process::Command::new("mkfifo")
                .arg(ready.with_extension("block"))
                .status()
                .unwrap()
                .success()
        );
        let pipe = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&ready)
            .unwrap();
        let mut pipe = tokio::net::unix::pipe::Receiver::from_file(pipe).unwrap();
        let script = format!(
            "echo ready > '{}'\nread line < '{}.block'\n",
            ready.display(),
            ready.display()
        );
        let cancel = async {
            let mut mark = [0; 6];
            tokio::time::timeout(Duration::from_secs(10), pipe.read_exact(&mut mark))
                .await
                .unwrap()
                .unwrap();
            assert_eq!(&mark, b"ready\n");
            scripts.cancel(Some(&id)).await;
            assert!(scripts.0.lock().unwrap().is_empty());
        };
        let (result, ()) = tokio::join!(
            scripts.run(
                id.clone(),
                Canceled::new(),
                Timestamp(u64::MAX),
                script.into_bytes()
            ),
            cancel
        );
        assert_eq!(result.unwrap_err(), Class::interrupted());
    }
}
