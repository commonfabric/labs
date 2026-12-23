//! Drives a signed deployment and its operator through the shipped binaries.
use commonfabric_core_identity::{MlDsa65Did, SigningKey};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::OnceLock,
};

pub fn did(n: u8) -> String {
    SigningKey::from_seed(&[n; 32]).did().to_string()
}

pub struct Server<'a> {
    child: Child,
    pub origin: String,
    root: &'a Path,
    cli: &'a Path,
}

impl Drop for Server<'_> {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
impl<'a> Server<'a> {
    /// Stops the server as an operator would and waits for its clean exit.
    /// The exit checkpoints what the server holds, such as the streaming
    /// restore journal that granting a second owner opens, and writes the
    /// coverage profile of an instrumented build. Dropping a server kills
    /// it instead, as a crash would.
    #[allow(dead_code)]
    pub fn stop(mut self) {
        #[cfg(unix)]
        {
            assert!(
                Command::new("kill")
                    .args(["-TERM", &self.child.id().to_string()])
                    .status()
                    .unwrap()
                    .success()
            );
            assert!(self.child.wait().unwrap().success());
        }
    }

    pub fn start(root: &'a Path, cli: &'a Path) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_commonfabric-row-server"))
            .args(["--compile-mode", "in-process"])
            .arg(root.join("config.json"))
            .env_remove("CF_AUTHORITY")
            .env("TOKIO_WORKER_THREADS", "2")
            .env("CF_SIGNING_SEED_FILE", root.join("seed"))
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stderr = BufReader::new(child.stderr.take().unwrap());
        let addr = loop {
            let mut line = String::new();
            let length = stderr.read_line(&mut line).unwrap();
            assert_ne!(length, 0, "The server stopped");
            if let Some(addr) = line.strip_prefix("Common Fabric server listening on ") {
                break addr.trim().to_string();
            }
            eprint!("{line}");
        };
        std::thread::spawn(move || std::io::copy(&mut stderr, &mut std::io::stderr()));
        Self {
            child,
            origin: format!("ws://{addr}"),
            root,
            cli,
        }
    }
    pub fn address(&self, path: &str) -> String {
        format!(
            "cf://{}/{}",
            &self.origin[5..],
            path.splitn(4, '/').nth(3).unwrap()
        )
    }
    pub fn command(&self, n: u8, args: &[&str]) -> Command {
        let cli = self.cli;
        let mut cmd = if args.contains(&"--confirm-stdin") {
            let mut terminal = Command::new("python3");
            terminal
                .arg(concat!(
                    env!("CARGO_MANIFEST_DIR"),
                    "/../tests/terminal_input.py"
                ))
                .arg(cli);
            terminal
        } else {
            Command::new(cli)
        };
        cmd.current_dir(self.root)
            .env_remove("CF_KEY_FILE")
            .env("CF_SEED", hex::encode([n; 32]))
            .env("CF_SERVER", &self.origin)
            .env("CF_DEPLOYMENT", did(9))
            .env("CF_JOURNAL", self.root.join(format!("journal-{n}")))
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped());
        cmd
    }
    pub fn call(&self, n: u8, args: &[&str]) -> Value {
        let mut child = self
            .command(n, args)
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        if args.contains(&"--confirm-stdin") {
            child.stdin.take().unwrap().write_all(b"yes\n").unwrap();
        }
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{args:?} {} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        serde_json::from_slice(&output.stdout).unwrap()
    }

    /// Wakes the followers of a publication, and checks how many end in each
    /// state. The command succeeds only if all of them are current.
    pub fn wake(&self, source: &str, lineage: &str, states: &Value) {
        let output = self
            .command(1, &["wake-followers", source, lineage])
            .output()
            .unwrap();
        let reply: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(&reply["states"], states, "{reply}");
        let current = states.as_object().unwrap().keys().all(|s| s == "current");
        assert_eq!(output.status.success(), current, "{reply}");
    }
}

pub fn database(root: &Path, space: &str) -> PathBuf {
    let hash = hex::encode(
        space
            .rsplit('/')
            .next()
            .unwrap()
            .parse::<MlDsa65Did>()
            .unwrap()
            .digest(),
    );
    root.join("spaces/data")
        .join(&hash[..2])
        .join(&hash[2..4])
        .join(hash)
        .join("space.sqlite")
}

pub fn setup(root: &Path) -> PathBuf {
    // Parallel fixtures launch the same executable. A rebuild can replace
    // it between two commands in another fixture.
    static CLI: OnceLock<PathBuf> = OnceLock::new();
    let cli = CLI.get_or_init(|| {
        let bin = Path::new(env!("CARGO_BIN_EXE_commonfabric-row-server"))
            .parent()
            .unwrap();
        let mut build = Command::new(env!("CARGO"));
        build.args(["build", "--locked", "--workspace", "--bin", "cf"]);
        if bin.ends_with("release") {
            build.arg("--release");
        }
        assert!(build.status().unwrap().success());
        bin.join(format!("cf{}", std::env::consts::EXE_SUFFIX))
    });

    fs::create_dir(root.join("public")).unwrap();
    fs::create_dir(root.join("spaces")).unwrap();
    fs::write(root.join("seed"), [9; 32]).unwrap();
    fs::write(
        root.join("spaces/follow.json"),
        json!({"operators":[did(1)]}).to_string(),
    )
    .unwrap();
    let creation = json!({
        "creators":{did(1):4},"sender_role":true,
        "invitation_lifetime_ms":120000,"invitation_by_secret":true
    });
    let config = json!({
        "listen":"127.0.0.1:0","static_dir":root.join("public"),
        "data_dir":root,"server":did(9)
    });
    fs::write(root.join("creation.json"), creation.to_string()).unwrap();
    fs::write(root.join("config.json"), config.to_string()).unwrap();
    cli.clone()
}
