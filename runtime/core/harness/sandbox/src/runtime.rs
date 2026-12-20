//! Platform selection, network namespaces and the OCI bundle (TOOL-24).

use std::{
    env, fs, io,
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
};

use harness_loop::Fault;
use harness_records::{Destination, NetworkPosture};
use serde_json::{Value, json};
use tokio::process::Command;

use super::{config, fault};

pub(super) struct Runtime {
    pub binary: PathBuf,
    rootfs: PathBuf,
    policy: PathBuf,
    rootless: bool,
    network: &'static str,
    pub pasta: Option<Vec<String>>,
}

fn setting(key: &str, fallback: PathBuf) -> PathBuf {
    env::var_os(key).map_or(fallback, PathBuf::from)
}

fn executable(path: &Path) -> bool {
    path.is_file() && fs::metadata(path).is_ok_and(|m| m.permissions().mode() & 0o111 != 0)
}

fn port(value: &str) -> Result<u16, Fault> {
    let (host, port) = value.split_once(':').unwrap_or_default();
    if matches!(host, "localhost" | "127.0.0.1" | "host.docker.internal")
        && let Ok(port @ 1..) = port.parse::<u16>()
    {
        return Ok(port);
    }
    Err(config(
        "A constrained destination must name a loopback host and port.",
    ))
}

impl Runtime {
    pub fn new(posture: &NetworkPosture, destination: Option<&Destination>) -> Result<Self, Fault> {
        let mac = cfg!(target_os = "macos");
        let home = PathBuf::from(env::var_os("HOME").unwrap_or_default());
        let linux = home.join(".local/share/runsc-cfc");
        let store = if mac {
            setting(
                "CFC_VM_HOME",
                home.join("Library/Application Support/cfc-vm"),
            )
        } else {
            linux.clone()
        };
        let policy = linux.join("cfc-policy.json");
        let binary = setting("CF_HARNESS_RUNSC_BINARY", store.join("bin/runsc"));
        let rootfs = setting(
            "CF_HARNESS_SANDBOX_ROOTFS",
            store.join("images/kitchensink"),
        );
        let policy = setting(
            "CF_HARNESS_RUNSC_CFC_POLICY",
            if mac && !policy.exists() {
                store.join("policy.json")
            } else {
                policy
            },
        );
        let root = rustix::process::geteuid().is_root();
        let rootless = !mac && !root && env::var_os("CF_HARNESS_RUNSC_BINARY").is_none();
        let mut network = "none";
        let mut pasta = None;
        if !matches!(posture, NetworkPosture::None {}) {
            let general = matches!(posture, NetworkPosture::General {});
            if general && !matches!(destination, Some(Destination::OpenInternet {})) {
                return Err(config(
                    "General networking requires the open internet destination.",
                ));
            }
            if mac {
                if !general {
                    return Err(config(
                        "The macOS VM cannot confine forwarding to selected destinations.",
                    ));
                }
                network = "sandbox";
            } else {
                let ports = if let NetworkPosture::Constrained { destinations } = posture {
                    if destinations.is_empty() {
                        return Err(config("The network has no destinations."));
                    }
                    destinations
                        .iter()
                        .map(|d| port(d).map(|p| p.to_string()))
                        .collect::<Result<Vec<_>, _>>()?
                        .join(",")
                } else {
                    "none".to_owned()
                };
                network = "host";
                let mut args = vec![];
                if root {
                    args.extend(["unshare", "--mount", "--propagation", "private", "--"]);
                }
                args.extend([
                    "pasta", "--quiet", "-4", "-t", "none", "-u", "none", "-T", &ports, "-U",
                    "none",
                ]);
                if general {
                    args.extend([
                        "--config-net",
                        "-a",
                        "10.0.2.15",
                        "-n",
                        "24",
                        "-g",
                        "10.0.2.2",
                        "--no-map-gw",
                        "--dns-forward",
                        "10.0.2.2",
                    ]);
                } else {
                    args.extend(["--no-dhcp", "--no-ndp", "--no-dhcpv6", "--no-ra"]);
                }
                if root {
                    args.extend(["--netns-only", "--runas", "0"]);
                }
                pasta = Some(args.into_iter().map(String::from).collect());
            }
        }
        Ok(Self {
            binary,
            rootfs,
            policy,
            rootless,
            network,
            pasta,
        })
    }

    pub fn check(&self) -> Result<(), Fault> {
        if !self.binary.is_absolute() || !executable(&self.binary) {
            return Err(fault(format!("Missing runsc executable {:?}", self.binary)));
        }
        if !self.rootfs.is_absolute() || !self.rootfs.is_dir() {
            return Err(fault(format!("Missing sandbox rootfs {:?}", self.rootfs)));
        }
        if !self.policy.is_absolute()
            || !self.policy.is_file()
            || fs::File::open(&self.policy).is_err()
        {
            return Err(fault(format!("Missing runsc CFC policy {:?}", self.policy)));
        }
        if let Some(args) = &self.pasta {
            for name in [args[0].as_str(), "pasta", "setpriv"] {
                if !env::split_paths(&env::var_os("PATH").unwrap_or_default())
                    .any(|p| executable(&p.join(name)))
                {
                    return Err(fault(format!("Missing network helper {name}")));
                }
            }
        }
        Ok(())
    }

    /// Every command, including state and teardown, uses the same root.
    pub fn flags(&self, command: &mut Command, state: &Path) {
        command.arg("--root").arg(state).arg("--ignore-cgroups");
        if self.rootless {
            command.arg("--rootless");
        }
        command
            .arg(format!("--network={}", self.network))
            .args(["--overlay2=root:memory", "--cfc", "--cfc-policy"])
            .arg(&self.policy);
    }

    /// Only the attached launcher enters pasta's PID namespace.
    pub fn launcher(&self, dir: &Path) -> Command {
        if let Some(args) = &self.pasta {
            let mut command = Command::new(&args[0]);
            command
                .args(&args[1..])
                .arg("--log-file")
                .arg(dir.join("pasta.log"))
                .args(["--", "setpriv", "--pdeathsig", "KILL", "--", "/bin/sh"]);
            command
        } else {
            Command::new("/bin/sh")
        }
    }

    pub fn bundle(
        &self,
        dir: &Path,
        binds: Vec<Value>,
        cwd: &str,
        args: &[String],
    ) -> io::Result<()> {
        let mut mounts = vec![
            json!({"destination":"/proc","type":"proc","source":"proc","options":[]}),
            json!({"destination":"/dev","type":"tmpfs","source":"tmpfs","options":["nosuid","strictatime","mode=755","size=65536k"]}),
            json!({"destination":"/dev/pts","type":"devpts","source":"devpts","options":["nosuid","noexec","newinstance","ptmxmode=0666","mode=0620"]}),
            json!({"destination":"/dev/shm","type":"tmpfs","source":"shm","options":["nosuid","noexec","nodev","mode=1777","size=65536k"]}),
            json!({"destination":"/sys","type":"sysfs","source":"sysfs","options":["nosuid","noexec","nodev","ro"]}),
            json!({"destination":"/tmp","type":"tmpfs","source":"tmpfs","options":["nosuid","nodev","mode=1777","size=512m"]}),
        ];
        mounts.extend(binds);
        let mut namespaces = vec!["pid"];
        if self.pasta.is_none() {
            namespaces.push("network");
        } else {
            for (name, contents) in [
                (
                    "hosts",
                    "127.0.0.1\tlocalhost\n::1\tlocalhost ip6-localhost ip6-loopback\n127.0.0.1\thost.docker.internal\n",
                ),
                ("resolv.conf", "nameserver 10.0.2.2\n"),
            ] {
                let source = dir.join(name);
                fs::write(&source, contents)?;
                mounts.push(json!({"destination":format!("/etc/{name}"),"type":"bind","source":source,"options":["rbind","ro"]}));
            }
        }
        namespaces.extend(["ipc", "uts", "mount"]);
        let spec = json!({
            "ociVersion":"1.1.0",
            "process":{"terminal":false,"user":{"uid":0,"gid":0},"args":args,
                "env":["HOME=/root","PATH=/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin","TERM=xterm"],"cwd":cwd},
            "root":{"path":self.rootfs,"readonly":false},"hostname":"cf-harness","mounts":mounts,
            "linux":{"namespaces":namespaces.into_iter().map(|kind|json!({"type":kind})).collect::<Vec<_>>()}
        });
        fs::write(dir.join("config.json"), serde_json::to_vec_pretty(&spec)?)
    }
}
