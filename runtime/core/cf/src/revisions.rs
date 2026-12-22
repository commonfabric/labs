//! Keeps the revision that a working copy was read at, in a file beside its
//! lock. A pattern's lock serves every space that holds the lineage, while a
//! revision belongs to one of them, so the lock itself cannot carry it.

use std::{
    fs,
    io::ErrorKind,
    path::{Path, PathBuf},
};

use commonfabric_core_client::{Address, Result, usage};
use serde::{Deserialize, Serialize};

use crate::install::write_file;

/// What a revision counts: one lineage, on one branch of one space, as one
/// deployment serves it.
#[derive(Eq, PartialEq, Serialize, Deserialize)]
pub struct Target {
    space: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    branch: Option<u64>,
    lineage: String,
}

impl Target {
    pub fn new(space: &Address, branch: Option<u64>, lineage: &str) -> Result<Self> {
        let space = Address::new(
            space.authority().clone(),
            space.space().map(str::to_owned),
            None,
            vec![],
        )?;
        Ok(Self {
            space: space.to_string(),
            branch,
            lineage: lineage.into(),
        })
    }
}

#[derive(Serialize, Deserialize)]
struct Entry {
    #[serde(flatten)]
    target: Target,
    revision: u64,
}

fn file(lock: &Path) -> PathBuf {
    let mut name = lock.as_os_str().to_owned();
    name.push(".revisions");
    name.into()
}

fn load(lock: &Path) -> Result<Vec<Entry>> {
    let path = file(lock);
    let bytes = match fs::read(&path) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(vec![]),
        result => result?,
    };
    Ok(serde_json::from_slice(&bytes).map_err(|_| {
        usage(&format!(
            "Invalid {}. Pass --revision with the revision your source was read at.",
            path.display()
        ))
    })?)
}

/// The revision recorded for the source beside `lock`, if there is one.
pub fn read(lock: &Path, target: &Target) -> Result<Option<u64>> {
    Ok(load(lock)?
        .into_iter()
        .find(|entry| entry.target == *target)
        .map(|entry| entry.revision))
}

/// Records that the source beside `lock` is what `target` holds at
/// `revision`. A write that fails leaves an earlier revision, and the next
/// save is refused. A save with `--revision` replaces a file that cannot be
/// read, and other spaces' saves then need theirs.
pub fn write(lock: &Path, target: Target, revision: u64) -> Result<()> {
    let mut entries = load(lock).unwrap_or_default();
    entries.retain(|entry| entry.target != target);
    entries.push(Entry { target, revision });
    let mut text = serde_json::to_string_pretty(&entries)?;
    text.push('\n');
    write_file(&file(lock), &text)
}
