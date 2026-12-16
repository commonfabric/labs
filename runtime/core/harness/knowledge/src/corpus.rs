//! Searches the directory handles opened for this session. Every lookup
//! opens one component relative to its parent and refuses symbolic links.

use std::{
    fs::File,
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use harness_loop::{Canceled, Fault};
use harness_records::{Class, Label, ToolOutcome};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat};
use serde_json::{Value, json};

use super::{RESULTS, config, success};

const MAX_DEPTH: usize = 32;
const MAX_ENTRIES: usize = 20_000;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_FILE: u64 = 1024 * 1024;
const MAX_PASSAGE: usize = 512;

pub(super) fn validate(roots: &[PathBuf]) -> Result<(), Fault> {
    if !(1..=32).contains(&roots.len())
        || roots.iter().any(|path| {
            !path.is_absolute()
                || path.parent().is_none()
                || path.components().any(|c| c == Component::ParentDir)
        })
    {
        return Err(config(
            "Expected 1 to 32 absolute documentation directories without parent traversal.",
        ));
    }
    Ok(())
}

fn flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK
}

fn directory(path: &Path) -> io::Result<File> {
    let flags = flags() | OFlags::DIRECTORY;
    let mut dir = open("/", flags, Mode::empty())?;
    for component in path.components() {
        if let Component::Normal(name) = component {
            dir = openat(dir, name, flags, Mode::empty())?;
        }
    }
    Ok(dir.into())
}

pub(super) struct Corpus {
    roots: Arc<Vec<File>>,
    label: Label,
}

/// A dropped invocation must also stop the blocking filesystem walk.
struct Stop(Canceled);

impl Drop for Stop {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

impl Corpus {
    pub(super) fn open(paths: &[PathBuf], label: Label) -> Result<Self, Fault> {
        let roots = paths
            .iter()
            .map(|p| directory(p))
            .collect::<io::Result<_>>()
            .map_err(|_| {
                config("Cannot open a documentation directory without following links.")
            })?;
        Ok(Self {
            roots: Arc::new(roots),
            label,
        })
    }

    pub(super) async fn search(&self, query: &str) -> Result<ToolOutcome, Class> {
        let roots = self.roots.clone();
        let stop = Stop(Canceled::new());
        let mut search = Search {
            canceled: stop.0.clone(),
            phrase: query.trim().to_ascii_lowercase(),
            entries: MAX_ENTRIES,
            bytes: MAX_BYTES,
            passages: vec![],
        };
        let passages = tokio::task::spawn_blocking(move || {
            for (number, root) in roots.iter().enumerate() {
                search.walk(root, &PathBuf::from((number + 1).to_string()), 0)?;
                if search.passages.len() == RESULTS {
                    break;
                }
            }
            Ok::<_, io::Error>(search.passages)
        })
        .await
        .map_err(|_| Class::fault())?
        .map_err(|_| Class::fault())?;
        let mut outcome = success(json!({"passages":passages}));
        outcome.label = Some(self.label.clone());
        Ok(outcome)
    }
}

struct Search {
    canceled: Canceled,
    phrase: String,
    entries: usize,
    bytes: u64,
    passages: Vec<Value>,
}

impl Search {
    /// Sorts each directory before searching so the same passages win the
    /// result limit regardless of the filesystem's enumeration order.
    fn walk(&mut self, dir: &File, prefix: &Path, depth: usize) -> io::Result<()> {
        let mut names = vec![];
        for entry in Dir::read_from(dir)? {
            let entry = entry?;
            self.entries = self
                .entries
                .checked_sub(1)
                .ok_or_else(|| io::Error::other("Documentation entry limit"))?;
            if self.canceled.is_canceled() {
                return Ok(());
            }
            if let Ok(name) = entry.file_name().to_str()
                && !matches!(name, "." | "..")
            {
                names.push(name.to_owned());
            }
        }
        names.sort_unstable();
        for name in names {
            if self.canceled.is_canceled() || self.passages.len() == RESULTS {
                break;
            }
            let path = prefix.join(&name);
            if path.as_os_str().len() > 384 {
                continue;
            }
            // Skip devices, pipes and unrelated files before opening.
            // Recheck the opened handle in case the entry changed.
            let stat = statat(dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW)?;
            let options = match FileType::from_raw_mode(stat.st_mode) {
                FileType::Directory if depth < MAX_DEPTH => flags() | OFlags::DIRECTORY,
                FileType::RegularFile
                    if matches!(
                        path.extension().and_then(|s| s.to_str()),
                        Some("md" | "mdx" | "txt")
                    ) =>
                {
                    flags() | OFlags::NOCTTY
                }
                _ => continue,
            };
            let fd = match openat(dir, name.as_str(), options, Mode::empty()) {
                Ok(fd) => fd,
                Err(rustix::io::Errno::LOOP | rustix::io::Errno::NOENT) => continue,
                Err(e) => return Err(e.into()),
            };
            let file = File::from(fd);
            let meta = file.metadata()?;
            if options.contains(OFlags::DIRECTORY) {
                self.walk(&file, &path, depth + 1)?;
            } else if meta.is_file() && meta.nlink() == 1 && meta.len() <= MAX_FILE {
                self.read(file, &path)?;
            }
        }
        Ok(())
    }

    fn read(&mut self, file: File, path: &Path) -> io::Result<()> {
        let mut bytes = vec![];
        file.take(MAX_FILE.min(self.bytes) + 1)
            .read_to_end(&mut bytes)?;
        self.bytes = self
            .bytes
            .checked_sub(bytes.len() as u64)
            .ok_or_else(|| io::Error::other("Documentation byte limit"))?;
        let Ok(text) = std::str::from_utf8(&bytes) else {
            return Ok(());
        };
        if bytes.len() as u64 > MAX_FILE {
            return Ok(());
        }
        for (line, passage) in text.lines().enumerate() {
            if self.canceled.is_canceled() || self.passages.len() == RESULTS {
                break;
            }
            if let Some(at) = passage.to_ascii_lowercase().find(&self.phrase) {
                let start = passage.floor_char_boundary(at.saturating_sub(96));
                let end = passage.floor_char_boundary((start + MAX_PASSAGE).min(passage.len()));
                self.passages
                    .push(json!({"document":path, "line":line+1, "quoted":&passage[start..end]}));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use std::{fs, os::unix::fs::symlink};

    use harness_kit::temp::TempDir;

    use super::*;

    #[test]
    fn roots_refuse_traversal_and_links_even_in_an_ancestor() {
        let dir = TempDir::new("roots").unwrap();
        for root in ["relative", "/", "/docs/../keys"] {
            assert!(validate(&[root.into()]).is_err());
        }
        let link = dir.path().join("alias");
        fs::create_dir(dir.path().join("manual")).unwrap();
        symlink(dir.path(), &link).unwrap();
        assert!(directory(&link).is_err());
        assert!(directory(&link.join("manual")).is_err());
    }

    #[tokio::test]
    async fn search_stays_with_the_open_root_and_bounds_files_passages_and_results() {
        let dir = TempDir::new("pinned").unwrap();
        let path = dir.path().join("docs");
        fs::create_dir(&path).unwrap();
        let docs = Corpus::open(std::slice::from_ref(&path), Label::default()).unwrap();
        fs::write(path.join("a.md"), "rye".repeat(400_000)).unwrap();
        fs::write(
            path.join("b.txt"),
            format!("{}Rye{}\n", "é".repeat(300), "🍞".repeat(200)).repeat(30),
        )
        .unwrap();
        fs::rename(&path, dir.path().join("original")).unwrap();
        symlink(dir.path(), &path).unwrap();
        fs::write(dir.path().join("replacement.md"), "rye outside").unwrap();
        let fields = docs
            .search("rye")
            .await
            .unwrap()
            .view
            .unwrap()
            .fields
            .unwrap();
        let passages = fields["passages"].as_array().unwrap();
        assert_eq!(passages.len(), RESULTS);
        for passage in passages {
            assert_eq!(passage["document"], "1/b.txt");
            let text = passage["quoted"].as_str().unwrap();
            assert!(text.contains("Rye") && text.len() <= MAX_PASSAGE);
        }
    }
}
