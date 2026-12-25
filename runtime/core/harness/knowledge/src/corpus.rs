//! Searches the directory handles opened for this session. Every lookup
//! opens one component relative to its parent and refuses symbolic links.

use std::{
    collections::BTreeSet,
    fs::{self, File, Metadata},
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::{Component, Path, PathBuf},
    sync::Arc,
};

use harness_loop::{Canceled, Fault};
use harness_records::{Class, Label, SourceRead, ToolOutcome};
use rustix::fs::{AtFlags, Dir, FileType, Mode, OFlags, open, openat, statat};
use serde_json::{Value, json};

use super::{RESULTS, config, success};

const MAX_DEPTH: usize = 32;
const MAX_ENTRIES: usize = 20_000;
const MAX_BYTES: u64 = 32 * 1024 * 1024;
const MAX_FILE: u64 = 1024 * 1024;
const MAX_PASSAGE: usize = 512;

pub(super) fn validate(roots: &[PathBuf]) -> Result<(), Fault> {
    if !(1..=32).contains(&roots.len()) || roots.iter().any(|path| !super::absolute_path(path)) {
        return Err(config(
            "Expected 1 to 32 absolute documentation directories without parent traversal.",
        ));
    }
    Ok(())
}

fn flags() -> OFlags {
    OFlags::RDONLY | OFlags::CLOEXEC | OFlags::NOFOLLOW | OFlags::NONBLOCK
}

type Identity = (u64, u64);

fn identity(meta: &Metadata) -> Identity {
    (meta.dev(), meta.ino())
}

/// Compares both directions by directory identity. A mask may name an absent
/// file, in which case its existing ancestors still protect the future file.
pub(super) fn disjoint(roots: &[PathBuf], hidden: &[PathBuf]) -> Result<(), Fault> {
    validate(roots)?;
    let exposed = || config("Child documentation overlaps a path hidden by its parent.");
    let mut masks = BTreeSet::new();
    let mut ancestors = BTreeSet::new();
    for path in hidden {
        for ancestor in path.ancestors() {
            match fs::metadata(ancestor) {
                Ok(meta) => {
                    ancestors.insert(identity(&meta));
                    if ancestor == path {
                        masks.insert(identity(&meta));
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::NotFound => continue,
                Err(_) => return Err(exposed()),
            }
        }
    }
    for path in roots {
        let dir = directory(path, &masks).map_err(|_| exposed())?;
        if ancestors.contains(&identity(&dir.metadata().map_err(|_| exposed())?)) {
            return Err(exposed());
        }
    }
    Ok(())
}

/// Checks the handle at each step, including the filesystem root, before
/// using it to open another component.
fn directory(path: &Path, excluded: &BTreeSet<Identity>) -> io::Result<File> {
    let flags = flags() | OFlags::DIRECTORY;
    let mut dir = File::from(open("/", flags, Mode::empty())?);
    for component in path.components() {
        match component {
            Component::RootDir => (),
            Component::Normal(name) => dir = openat(&dir, name, flags, Mode::empty())?.into(),
            _ => return Err(io::ErrorKind::InvalidInput.into()),
        }
        if excluded.contains(&identity(&dir.metadata()?)) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
    }
    Ok(dir)
}

/// Opens the signing key through the same no-follow walk as a corpus root.
pub(super) fn identity_file(path: &Path) -> io::Result<File> {
    let parent = path.parent().ok_or(io::ErrorKind::InvalidInput)?;
    let name = path.file_name().ok_or(io::ErrorKind::InvalidInput)?;
    let dir = directory(parent, &BTreeSet::new())?;
    Ok(openat(dir, name, flags() | OFlags::NOCTTY, Mode::empty())?.into())
}

pub(super) struct Corpus {
    roots: Arc<Vec<File>>,
    excluded: Arc<BTreeSet<Identity>>,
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
    pub(super) fn open(
        paths: &[PathBuf],
        label: Label,
        private: &[PathBuf],
    ) -> Result<Self, Fault> {
        let mut excluded = BTreeSet::new();
        for path in private {
            let meta = fs::metadata(path)
                .map_err(|_| config("Cannot identify a private harness directory."))?;
            if !meta.is_dir() {
                return Err(config("Expected a private harness directory."));
            }
            excluded.insert(identity(&meta));
        }
        let roots = paths
            .iter()
            .map(|p| directory(p, &excluded))
            .collect::<io::Result<_>>()
            .map_err(|_| {
                config("Documentation must be accessible without crossing a link or a private harness directory.")
            })?;
        Ok(Self {
            roots: Arc::new(roots),
            excluded: Arc::new(excluded),
            label,
        })
    }

    pub(super) async fn search(&self, query: &str) -> Result<ToolOutcome, Class> {
        let roots = self.roots.clone();
        let stop = Stop(Canceled::new());
        let mut search = Search {
            canceled: stop.0.clone(),
            excluded: self.excluded.clone(),
            phrase: query.trim().to_ascii_lowercase(),
            entries: MAX_ENTRIES,
            bytes: MAX_BYTES,
            passages: vec![],
            sources: vec![],
        };
        let (passages, sources) = tokio::task::spawn_blocking(move || {
            for (number, root) in roots.iter().enumerate() {
                search.walk(root, &PathBuf::from((number + 1).to_string()), 0)?;
                if search.passages.len() == RESULTS {
                    break;
                }
            }
            Ok::<_, io::Error>((search.passages, search.sources))
        })
        .await
        .map_err(|_| Class::fault())?
        .map_err(|_| Class::fault())?;
        let mut outcome = success(json!({"passages":passages}));
        outcome.label = Some(self.label.clone());
        outcome.sources = sources;
        Ok(outcome)
    }
}

struct Search {
    excluded: Arc<BTreeSet<Identity>>,
    canceled: Canceled,
    phrase: String,
    entries: usize,
    bytes: u64,
    passages: Vec<Value>,
    /// The documents that hold the passages.
    sources: Vec<SourceRead>,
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
            let stat = match statat(dir, name.as_str(), AtFlags::SYMLINK_NOFOLLOW) {
                Ok(stat) => stat,
                Err(rustix::io::Errno::NOENT) => continue,
                Err(e) => return Err(e.into()),
            };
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
                if !self.excluded.contains(&identity(&meta)) {
                    self.walk(&file, &path, depth + 1)?;
                }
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
        let before = self.passages.len();
        let mut whole = true;
        for (line, passage) in text.lines().enumerate() {
            if self.canceled.is_canceled() || self.passages.len() == RESULTS {
                whole = false;
                break;
            }
            let Some(at) = passage.to_ascii_lowercase().find(&self.phrase) else {
                whole = false;
                continue;
            };
            let start = passage.floor_char_boundary(at.saturating_sub(96));
            let end = passage.floor_char_boundary((start + MAX_PASSAGE).min(passage.len()));
            whole &= end - start == passage.len();
            self.passages
                .push(json!({"document":path, "line":line+1, "quoted":&passage[start..end]}));
        }
        if self.passages.len() > before {
            self.sources.push(SourceRead {
                whole,
                ..SourceRead::file(path.to_string_lossy().into(), &bytes)
            });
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
        assert!(directory(&link, &BTreeSet::new()).is_err());
        assert!(directory(&link.join("manual"), &BTreeSet::new()).is_err());
    }

    #[tokio::test]
    async fn tool_6_a_document_is_a_whole_source_where_the_passages_hold_all_of_it() {
        for (text, whole) in [
            ("One loaf of rye\nTwo loaves of rye\n".into(), true),
            ("One loaf of rye\nTwo loaves of spelt\n".into(), false),
            ("rye ".repeat(MAX_PASSAGE), false),
            ("One loaf of rye\n".repeat(RESULTS + 1), false),
        ] {
            let dir = TempDir::new("whole").unwrap();
            let path = dir.path().join("docs");
            fs::create_dir(&path).unwrap();
            fs::write(path.join("orders.md"), &text).unwrap();
            let docs = Corpus::open(std::slice::from_ref(&path), Label::default(), &[]).unwrap();
            let found = docs.search("rye").await.unwrap();
            assert_eq!(found.sources[0].whole, whole, "{text}");
        }
    }

    #[tokio::test]
    async fn search_stays_with_the_open_root_and_bounds_files_passages_and_results() {
        let dir = TempDir::new("pinned").unwrap();
        let path = dir.path().join("docs");
        fs::create_dir(&path).unwrap();
        let docs = Corpus::open(std::slice::from_ref(&path), Label::default(), &[]).unwrap();
        fs::write(path.join("a.md"), "rye".repeat(400_000)).unwrap();
        fs::write(
            path.join("b.txt"),
            format!("{}Rye{}\n", "é".repeat(300), "🍞".repeat(200)).repeat(30),
        )
        .unwrap();
        fs::rename(&path, dir.path().join("original")).unwrap();
        symlink(dir.path(), &path).unwrap();
        fs::write(dir.path().join("replacement.md"), "rye outside").unwrap();
        let found = docs.search("rye").await.unwrap();
        let document = format!("{}Rye{}\n", "é".repeat(300), "🍞".repeat(200)).repeat(30);
        assert_eq!(
            found.sources,
            [SourceRead {
                whole: false,
                ..SourceRead::file("1/b.txt".into(), document.as_bytes())
            }]
        );
        let fields = found.view.unwrap().fields.unwrap();
        let passages = fields["passages"].as_array().unwrap();
        assert_eq!(passages.len(), RESULTS);
        for passage in passages {
            assert_eq!(passage["document"], "1/b.txt");
            let text = passage["quoted"].as_str().unwrap();
            assert!(text.contains("Rye") && text.len() <= MAX_PASSAGE);
        }
    }
}
