//! The session's host binds and the smaller view a file tool gets.

use std::{
    collections::BTreeSet,
    fs, io,
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
};

use harness_loop::Fault;
use harness_records::{Mount, SnapshotProfile};
use serde_json::{Value, json};

use super::{config, fault};

/// Host directories are resolved once at open, and verified again before
/// each bind. A child may not turn a subdirectory into a wider mount by
/// naming a link under the parent's source.
pub(super) struct Mounts {
    pub cwd: String,
    pub entries: Vec<Mount>,
    hidden: Vec<String>,
    work: PathBuf,
}

fn clean(path: &Path) -> bool {
    path.is_absolute() && !path.components().any(|c| matches!(c, Component::ParentDir))
}

/// Rejects shared host subtrees before either the shell or a file tool
/// can see them. Directory identities also cover case-insensitive volumes.
fn disjoint(entries: &[Mount]) -> Result<(), Fault> {
    if entries.len() < 2 {
        return Ok(());
    }
    let mut roots = BTreeSet::new();
    let identity = |path: &Path| {
        fs::metadata(path)
            .map(|m| (m.dev(), m.ino()))
            .map_err(fault)
    };
    for mount in entries {
        if !roots.insert(identity(Path::new(&mount.source))?) {
            return Err(config("Sandbox mount sources overlap."));
        }
    }
    for mount in entries {
        for ancestor in Path::new(&mount.source).ancestors().skip(1) {
            if roots.contains(&identity(ancestor)?) {
                return Err(config("Sandbox mount sources overlap."));
            }
        }
    }
    Ok(())
}

/// Maps guest masks to the host paths they protect. An absent suffix can
/// appear between calls, so every bind checks the components again.
pub(super) fn masks(entries: &[Mount], hidden: &[String]) -> Result<Vec<PathBuf>, Fault> {
    let mut masked = Vec::new();
    for name in hidden {
        let (mount, rest) = locate(entries, Path::new(name))
            .ok_or_else(|| config("A mask must be inside a mount."))?;
        if rest == Path::new("") {
            return Err(config("A mask covers a mount."));
        }
        let mut path = Path::new(&mount.source).canonicalize().map_err(fault)?;
        let mut components = rest.components();
        while let Some(component) = components.next() {
            path.push(component);
            match fs::symlink_metadata(&path) {
                Ok(meta) if meta.is_symlink() => {
                    return Err(config("A mask names a symbolic link."));
                }
                Ok(_) => path = path.canonicalize().map_err(fault)?,
                Err(error) if error.kind() == io::ErrorKind::NotFound => {
                    path.push(components.as_path());
                    break;
                }
                Err(error) => return Err(fault(error)),
            }
        }
        masked.push(path);
    }
    Ok(masked)
}

impl Mounts {
    pub fn open(profile: &SnapshotProfile, root: &Path, hidden: &[String]) -> Result<Self, Fault> {
        let work = root.canonicalize().map_err(fault)?;
        let mut entries = profile.mounts.clone();
        let mut targets = BTreeSet::new();
        for mount in &mut entries {
            let target = Path::new(&mount.target);
            let source = Path::new(&mount.source);
            if !clean(target)
                || !clean(source)
                || target == Path::new("/")
                || !targets.insert(target.to_owned())
                || [
                    "/proc", "/sys", "/dev", "/etc", "/usr", "/bin", "/lib", "/lib64", "/sbin",
                ]
                .iter()
                .any(|p| target.starts_with(p))
            {
                return Err(config("Invalid or duplicate sandbox mount."));
            }
            let resolved = source.canonicalize().map_err(fault)?;
            if !resolved.is_dir() || resolved.starts_with(&work) {
                return Err(config("A mount must be a directory outside the work root."));
            }
            // macOS exposes the system temporary directories under /private.
            if resolved != source
                && !(cfg!(target_os = "macos")
                    && (source.starts_with("/tmp") || source.starts_with("/var"))
                    && resolved == Path::new("/private").join(source.strip_prefix("/").unwrap()))
            {
                return Err(config("A mount source passes through a symbolic link."));
            }
            mount.source = resolved
                .to_str()
                .ok_or_else(|| config("Invalid mount source."))?
                .into();
        }
        disjoint(&entries)?;
        entries.sort_by_key(|m| Path::new(&m.target).components().count());
        let masked = masks(&entries, hidden)?;
        let cwd = profile.working_directory.clone();
        let (mount, rest) = locate(&entries, Path::new(&cwd))
            .ok_or_else(|| config("The working directory must be inside a mount."))?;
        let host = Path::new(&mount.source).join(rest);
        if !host.is_dir()
            || host.canonicalize().map_err(fault)? != host
            || host.starts_with(&work)
            || masked.iter().any(|p| host.starts_with(p))
        {
            return Err(config("The working directory is unavailable."));
        }
        let mounts = Self {
            cwd,
            entries,
            hidden: hidden.to_vec(),
            work,
        };
        mounts.binds()?;
        Ok(mounts)
    }

    /// A file tool receives an absolute path and the one root it can walk.
    pub fn file(&self, name: &str, change: bool) -> Option<(&Mount, PathBuf)> {
        let path = Path::new(&self.cwd).join(name);
        let (mount, rest) = locate(&self.entries, &path)?;
        if rest == Path::new("") || (change && !mount.writable) || name.contains('\0') {
            return None;
        }
        // Remove redundant separators and current-directory components
        // after locate has excluded every parent traversal.
        Some((mount, path.components().collect()))
    }

    /// A hidden directory must disappear from listings too. Build its
    /// parent out of the visible siblings, so the guest never has a bind
    /// through which it can ask the host for another spelling of the name.
    pub fn binds(&self) -> Result<Vec<Value>, Fault> {
        let mut binds = vec![];
        let mut hidden = masks(&self.entries, &self.hidden)?;
        if self.work.canonicalize().map_err(fault)? != self.work {
            return Err(fault("The work root changed."));
        }
        hidden.push(self.work.clone());
        for m in &self.entries {
            let source = Path::new(&m.source);
            if source.canonicalize().map_err(fault)? != source
                || hidden.iter().any(|h| source.starts_with(h))
            {
                return Err(fault(
                    "A mount source changed or overlaps a hidden directory.",
                ));
            }
            project(
                source,
                Path::new(&m.target),
                m.writable,
                &hidden,
                &mut binds,
            )?;
        }
        Ok(binds)
    }
}

fn locate<'a, 'b>(entries: &'a [Mount], path: &'b Path) -> Option<(&'a Mount, &'b Path)> {
    if !clean(path) {
        return None;
    }
    entries
        .iter()
        .filter_map(|m| path.strip_prefix(&m.target).ok().map(|rest| (m, rest)))
        .max_by_key(|(m, _)| Path::new(&m.target).components().count())
}

fn project(
    source: &Path,
    target: &Path,
    writable: bool,
    hidden: &[PathBuf],
    binds: &mut Vec<Value>,
) -> Result<(), Fault> {
    if !hidden.iter().any(|p| p.starts_with(source)) {
        binds.push(json!({"destination":target,"source":source,"type":"bind","options":["rbind",if writable {"rw"} else {"ro"}]}));
        return Ok(());
    }
    binds.push(json!({"destination":target,"source":"tmpfs","type":"tmpfs","options":["ro","nosuid","nodev","noexec","mode=755","size=1m"]}));
    for entry in fs::read_dir(source).map_err(fault)? {
        let entry = entry.map_err(fault)?;
        let path = entry.path();
        let kind = entry.file_type().map_err(fault)?;
        if hidden.contains(&path) || !(kind.is_dir() || kind.is_file()) {
            continue;
        }
        project(
            &path,
            &target.join(entry.file_name()),
            writable,
            hidden,
            binds,
        )?;
    }
    Ok(())
}
