//! Read only regular files reached through held export directories.

use std::{collections::BTreeMap, fs::File, io::Read, os::unix::fs::MetadataExt, path::Path};

use harness_records::{EXPORT_FILES, FileForm};
use rustix::fs::{Dir, Mode, OFlags, open, openat};
use serde::{Serialize, de::DeserializeOwned};

use crate::{Result, require};

pub(super) type Tree = BTreeMap<String, Vec<u8>>;
const PATH: &str = "AH-ART-3: invalid export path";
const FLAGS: OFlags = OFlags::RDONLY
    .union(OFlags::CLOEXEC)
    .union(OFlags::NOFOLLOW)
    .union(OFlags::NONBLOCK);

pub(super) fn read(path: &Path) -> Result<Tree> {
    let root = open(path, FLAGS | OFlags::DIRECTORY, Mode::empty()).map_err(|_| PATH)?;
    let mut files = Tree::new();
    walk(root.into(), "", &mut files, 0)?;
    Ok(files)
}

fn owner_only(metadata: &std::fs::Metadata) -> Result<()> {
    require(
        metadata.mode() & 0o077 == 0,
        "AH-CFC-17: readable outside owner",
    )
}

fn walk(directory: File, prefix: &str, files: &mut Tree, depth: usize) -> Result<()> {
    require(depth < 128, PATH)?;
    owner_only(&directory.metadata().map_err(|_| PATH)?)?;
    for entry in Dir::read_from(&directory).map_err(|_| PATH)? {
        let entry = entry.map_err(|_| PATH)?;
        let name = entry.file_name().to_str().map_err(|_| PATH)?;
        if matches!(name, "." | "..") {
            continue;
        }
        let child = prefix.ends_with("children/");
        let folder = child || matches!(name, "children" | "outputs");
        require(
            if child {
                name.bytes()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
            } else if prefix.ends_with("outputs/") {
                harness_records::Digest::new(name).is_ok()
            } else {
                EXPORT_FILES
                    .iter()
                    .any(|file| file.path == name && (file.form == FileForm::Directory) == folder)
            },
            PATH,
        )?;
        let flags = if folder {
            FLAGS | OFlags::DIRECTORY
        } else {
            FLAGS
        };
        let mut file: File = openat(&directory, name, flags, Mode::empty())
            .map_err(|_| PATH)?
            .into();
        if folder {
            let count = files.len();
            walk(file, &format!("{prefix}{name}/"), files, depth + 1)?;
            require(files.len() > count, PATH)?;
        } else {
            let metadata = file.metadata().map_err(|_| PATH)?;
            require(metadata.is_file() && metadata.nlink() == 1, PATH)?;
            owner_only(&metadata)?;
            let mut content = Vec::new();
            file.read_to_end(&mut content)
                .map_err(|_| "AH-ART-1: unreadable file")?;
            files.insert(format!("{prefix}{name}"), content);
        }
    }
    Ok(())
}

pub(super) fn decode<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<T> {
    let value: T = serde_json::from_slice(bytes).map_err(|_| "RUN-17: malformed record")?;
    let encoded = serde_json::to_value(&value).map_err(|_| "RUN-17: invalid record")?;
    require(
        serde_json::from_slice::<serde_json::Value>(bytes).is_ok_and(|v| v == encoded),
        "RUN-17: unrecognized or omitted fields",
    )?;
    Ok(value)
}

pub(super) fn lines<T: DeserializeOwned + Serialize>(bytes: &[u8]) -> Result<Vec<T>> {
    if bytes.is_empty() {
        return Ok(Vec::new());
    }
    bytes
        .strip_suffix(b"\n")
        .ok_or("AH-ART-2: incomplete record")?
        .split(|b| *b == b'\n')
        .map(decode)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use harness_records::Event;

    #[test]
    fn a_log_is_read_whole_and_a_changed_one_is_refused() {
        let log = include_str!("../../records/examples/Event.session.jsonl");
        let whole = log.lines().count();
        assert_eq!(lines::<Event>(log.as_bytes()).unwrap().len(), whole);
        assert!(lines::<Event>(b"").unwrap().is_empty());

        let refused = |log: String| lines::<Event>(log.as_bytes()).unwrap_err().to_string();
        assert_eq!(
            refused(log.trim_end().into()),
            "AH-ART-2: incomplete record"
        );
        assert_eq!(refused(format!("{log}{{\n")), "RUN-17: malformed record");
        assert_eq!(
            refused(log.replacen('{', r#"{"note":"Ana was here","#, 1)),
            "RUN-17: unrecognized or omitted fields"
        );
    }
}
