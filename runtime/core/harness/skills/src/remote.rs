//! Skills on a public registry: a search of its index, and the files of one
//! skill at one commit of its public repository. Every string these return
//! was written by a stranger, so each is bounded and cleaned here.

use crate::registry::{manifest, valid_name};
use crate::store::digests;
use commonfabric_core_fetch::{self as web, Reach};
use harness_records::{Class, Digest};
use serde::Deserialize;
use serde_json::{Value, json};
use sha1::{Digest as _, Sha1};
use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};
use tokio::task::JoinSet;

const SEARCH_BYTES: usize = 256 * 1024;
const TREE_BYTES: usize = 8 * 1024 * 1024;
const FILE_BYTES: u64 = 256 * 1024;
const TOTAL_BYTES: u64 = 16 * 1024 * 1024;
const FILES: usize = 256;
const DEPTH: usize = 6;
/// How many manifests are read to find a skill whose directory has another
/// name than the skill.
const MANIFESTS: usize = 64;
const AT_ONCE: usize = 8;
const REQUEST: Duration = Duration::from_secs(20);
const JSON: &str = "application/json";

/// The services of a registry, which only a profile's settings name.
#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Services {
    /// The search of the index.
    pub search: String,
    /// The root of a GitHub REST API.
    pub repositories: String,
    /// The root of the raw files of the same repositories.
    pub files: String,
}

pub(crate) struct Remote {
    pub services: Services,
    pub reach: Reach,
}

/// Why a call has no result, in words the model may be shown. The message
/// holds only cleaned text.
#[derive(Debug)]
pub(crate) struct Refusal {
    pub class: &'static str,
    pub message: String,
    pub fields: Value,
    /// The registry address the refusal is about, once one has answered.
    pub url: Option<String>,
}

impl Refusal {
    pub fn new(class: &'static str, message: impl Into<String>) -> Self {
        Self {
            class,
            message: message.into(),
            fields: json!({}),
            url: None,
        }
    }

    fn at(mut self, url: &str) -> Self {
        self.url = Some(url.into());
        self
    }

    pub fn class(&self) -> Class {
        Class::new(self.class).unwrap()
    }
}

/// Text of a registry as one bounded line. It removes terminal sequences,
/// control characters and the format characters that hide or reorder text.
pub(crate) fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        let kind = match c {
            '\u{1b}' => chars.next(),
            '\u{9b}' => Some('['),
            '\u{9d}' => Some(']'),
            '\u{90}' => Some('P'),
            _ => None,
        };
        match kind {
            Some('[') => {
                for c in chars.by_ref() {
                    if ('@'..='~').contains(&c) {
                        break;
                    }
                }
            }
            Some(']' | 'P' | 'X' | '^' | '_') => {
                while let Some(c) = chars.next() {
                    if matches!(c, '\u{7}' | '\u{9c}')
                        || c == '\u{1b}' && chars.next_if_eq(&'\\').is_some()
                    {
                        break;
                    }
                }
            }
            Some(_) => {}
            None if c.is_whitespace() => out.push(' '),
            None if c.is_control() || hidden(c) => {}
            None => out.push(c),
        }
    }
    out.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(max)
        .collect()
}

fn hidden(c: char) -> bool {
    matches!(c,
        '\u{ad}' | '\u{34f}' | '\u{61c}' | '\u{115f}' | '\u{1160}' | '\u{17b4}' | '\u{17b5}'
        | '\u{180b}'..='\u{180f}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
        | '\u{2060}'..='\u{206f}' | '\u{3164}' | '\u{fe00}'..='\u{fe0f}' | '\u{feff}'
        | '\u{1bca0}'..='\u{1bca3}' | '\u{1d173}'..='\u{1d17a}'
        | '\u{ffa0}' | '\u{fff0}'..='\u{fffb}' | '\u{e0000}'..='\u{e0fff}')
}

fn segment(text: &str, max: usize, extra: &[u8]) -> bool {
    (1..=max).contains(&text.len())
        && text
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || extra.contains(&b))
        && text.bytes().any(|b| b != b'.')
}

pub(crate) fn owner(text: &str) -> bool {
    segment(text, 39, b"-")
}

/// A skill as the registry names it: `owner/repository/skill`.
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Id {
    owner: String,
    repository: String,
    skill: String,
}

impl Id {
    pub fn parse(text: &str) -> Option<Self> {
        let mut parts = text.split('/');
        let (o, repository, skill) = (parts.next()?, parts.next()?, parts.next()?);
        (parts.next().is_none()
            && owner(o)
            && segment(repository, 100, b"._-")
            && segment(skill, 100, b"._:-"))
        .then(|| Self {
            owner: o.into(),
            repository: repository.into(),
            skill: skill.into(),
        })
    }
}

impl std::fmt::Display for Id {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}/{}/{}", self.owner, self.repository, self.skill)
    }
}

/// A path of a skill's file that is safe to create on any host. It has no
/// hidden name, no parent step and nothing that needs quoting.
fn payload_path(path: &str) -> bool {
    path.split('/').count() <= DEPTH
        && path
            .split('/')
            .all(|name| segment(name, 100, b"._-") && !name.starts_with(['.', '-']))
}

/// A directory of the repository that a request can name.
fn location(path: &str) -> bool {
    path.is_empty() || path.split('/').all(|name| segment(name, 100, b"._-"))
}

#[derive(Clone, Deserialize)]
struct Entry {
    path: String,
    mode: String,
    #[serde(rename = "type")]
    kind: String,
    sha: String,
    size: Option<u64>,
}

/// Git's name for a file's content. A tree lists each file by it.
pub(crate) fn blob_id(bytes: &[u8]) -> String {
    let mut hash = Sha1::new();
    hash.update(format!("blob {}\0", bytes.len()));
    hash.update(bytes);
    hash.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// `path` below `directory`, where the empty directory is the root.
fn below<'a>(path: &'a str, directory: &str) -> Option<&'a str> {
    if directory.is_empty() {
        return Some(path);
    }
    path.strip_prefix(directory)?.strip_prefix('/')
}

/// The files of the skill at `directory`, or why the whole skill is refused.
/// Nothing is left out: a skill whose text names a file that is missing
/// would fail in ways its reader cannot explain.
fn payload(entries: &[Entry], directory: &str) -> Result<Vec<Entry>, Refusal> {
    let mut files = Vec::new();
    let mut refused = Vec::new();
    let mut seen = BTreeMap::<String, String>::new();
    let mut total = 0u64;
    for entry in entries {
        let Some(path) = below(&entry.path, directory) else {
            continue;
        };
        let regular = entry.kind == "blob" && matches!(entry.mode.as_str(), "100644" | "100755");
        if entry.kind == "tree" {
            continue;
        }
        if !regular || !payload_path(path) {
            refused.push(clean(path, 200));
            continue;
        }
        // A host that ignores case would write two such files as one.
        let mut end = path.len();
        loop {
            // The slash tells a directory from a file of the same name.
            let part = &path[..(end + 1).min(path.len())];
            if seen
                .insert(path[..end].to_ascii_lowercase(), part.into())
                .is_some_and(|held| held != part || end == path.len())
            {
                refused.push(path.into());
                break;
            }
            match path[..end].rfind('/') {
                Some(slash) => end = slash,
                None => break,
            }
        }
        let size = entry.size.unwrap_or(u64::MAX);
        total = total.saturating_add(size);
        if size > FILE_BYTES || total > TOTAL_BYTES || files.len() == FILES {
            return Err(Refusal::new(
                "size",
                format!(
                    "The skill is larger than the limits: {FILES} files, {FILE_BYTES} bytes for each file and {TOTAL_BYTES} bytes in total."
                ),
            ));
        }
        files.push(Entry {
            path: path.into(),
            ..entry.clone()
        });
    }
    if !refused.is_empty() {
        let count = refused.len();
        refused.truncate(20);
        return Err(Refusal {
            fields: json!({"paths":refused,"count":count}),
            ..Refusal::new(
                "payload",
                "The skill holds links, submodules, hidden files or paths that are not allowed.",
            )
        });
    }
    if !files.iter().any(|f| f.path == "SKILL.md") {
        return Err(Refusal::new("payload", "The skill has no SKILL.md file."));
    }
    Ok(files)
}

/// The files and origin of one skill at one commit.
#[derive(Debug)]
pub(crate) struct Fetched {
    pub name: String,
    pub description: String,
    pub invocation: crate::registry::Invocation,
    pub commit: String,
    pub directory: String,
    pub source: String,
    pub files: BTreeMap<String, Vec<u8>>,
}

#[derive(Deserialize)]
struct Tree {
    tree: Vec<Entry>,
    truncated: bool,
}

#[derive(Deserialize)]
struct Hits {
    skills: Vec<Value>,
}

fn unreadable(url: &str) -> Refusal {
    Refusal::new(
        "registry",
        "The registry answered with something that is not the expected data.",
    )
    .at(url)
}

/// A request of its own, so that several can run beside each other.
async fn fetch(
    url: String,
    accept: &'static str,
    max: usize,
    reach: Reach,
) -> Result<Vec<u8>, Refusal> {
    let read = tokio::time::timeout(REQUEST, web::read(&url, "cf-harness", accept, max, reach))
        .await
        .unwrap_or(Err(web::Error::Network));
    let refusal = match read {
        Ok((200, bytes)) => return Ok(bytes),
        Ok((301 | 302 | 303 | 307 | 308, _)) => Refusal::new(
            "moved",
            "The registry redirected the request. The skill's repository may have another name now.",
        ),
        Ok((404 | 422 | 451, _)) => Refusal::new(
            "not-found",
            "The registry has no public repository or file at this address.",
        ),
        Ok((403 | 429, _)) => Refusal::new(
            "rate-limited",
            "The registry refused the request, probably because too many came from this address. Try again later.",
        ),
        Ok((status, _)) => Refusal::new(
            "registry",
            format!("The registry answered with status {status}."),
        ),
        Err(web::Error::Size) => {
            Refusal::new("size", "The registry's answer is larger than its limit.")
        }
        Err(web::Error::Blocked) => {
            return Err(Refusal::new(
                "blocked-url",
                "The registry's address may not be used.",
            ));
        }
        Err(_) => {
            return Err(Refusal::new("unreachable", "The registry did not answer."));
        }
    };
    Err(refusal.at(&url))
}

fn encode(text: &str) -> String {
    text.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

/// Two parts of a path, either of which may be the empty root.
fn joined(base: &str, path: &str) -> String {
    let slash = if base.is_empty() || path.is_empty() {
        ""
    } else {
        "/"
    };
    format!("{base}{slash}{path}")
}

impl Remote {
    /// Searches the index and returns metadata alone, with the address that
    /// answered. No count or name in it is verified.
    pub async fn search(
        &self,
        query: &str,
        owner: Option<&str>,
        limit: usize,
    ) -> Result<(Value, String), Refusal> {
        let mut url = format!("{}?q={}&limit={limit}", self.services.search, encode(query));
        if let Some(owner) = owner {
            url += &format!("&owner={}", encode(owner));
        }
        let bytes = fetch(url.clone(), JSON, SEARCH_BYTES, self.reach).await?;
        let hits: Hits = serde_json::from_slice(&bytes).map_err(|_| unreadable(&url))?;
        let mut skills = Vec::new();
        let mut rejected = 0;
        for hit in &hits.skills {
            let source = hit["source"].as_str().unwrap_or_default();
            let id = hit["id"].as_str().unwrap_or_default();
            let known = Id::parse(id)
                .is_some_and(|id| format!("{}/{}", id.owner, id.repository) == source)
                && owner.is_none_or(|owner| {
                    source
                        .split('/')
                        .next()
                        .is_some_and(|o| o.eq_ignore_ascii_case(owner))
                });
            if !known {
                rejected += 1;
                continue;
            }
            if skills.len() < limit {
                skills.push(json!({
                    "id": id, "source": source,
                    "name": clean(hit["name"].as_str().unwrap_or_default(), 200),
                    "installs_unverified": hit["installs"].as_u64(),
                }));
            }
        }
        Ok((json!({"skills":skills,"rejected":rejected}), url))
    }

    /// Reads several files of the repository, a few at a time. Each entry's
    /// path is below `base`.
    async fn fetch_all(
        &self,
        base: &str,
        entries: Vec<Entry>,
    ) -> Result<BTreeMap<String, Vec<u8>>, Refusal> {
        let mut files = BTreeMap::new();
        let mut waiting = entries.into_iter();
        let mut active = JoinSet::new();
        loop {
            while active.len() < AT_ONCE
                && let Some(entry) = waiting.next()
            {
                let url = joined(base, &entry.path);
                let reach = self.reach;
                active.spawn(async move {
                    let size = entry.size.unwrap_or(0) as usize;
                    let bytes = fetch(url.clone(), "*/*", size, reach).await?;
                    // The commit's tree names the content, so nothing else
                    // that the file service sends is taken for the file.
                    if blob_id(&bytes) != entry.sha {
                        return Err(unreadable(&url));
                    }
                    Ok((entry.path, bytes))
                });
            }
            let Some(done) = active.join_next().await else {
                return Ok(files);
            };
            let (path, bytes) =
                done.map_err(|_| Refusal::new("registry", "A download stopped."))??;
            files.insert(path, bytes);
        }
    }

    /// The directory that holds the skill. Its name decides, or the name in
    /// its manifest where no directory has the skill's name.
    async fn locate(
        &self,
        id: &Id,
        base: &str,
        entries: &[Entry],
        asked: Option<&str>,
    ) -> Result<String, Refusal> {
        let mut manifests: Vec<_> = entries
            .iter()
            .filter(|e| e.kind == "blob" && matches!(e.mode.as_str(), "100644" | "100755"))
            .filter_map(|e| {
                let directory = match e.path.rsplit_once('/') {
                    Some((directory, "SKILL.md")) => directory,
                    None if e.path == "SKILL.md" => "",
                    _ => return None,
                };
                location(directory).then(|| (directory.to_owned(), e.clone()))
            })
            .collect();
        let named = |directory: &str| {
            let name = match directory.rsplit('/').next() {
                Some("") | None => &id.repository,
                Some(name) => name,
            };
            name == id.skill
        };
        // A stated directory need not have the skill's name, but then its
        // manifest does.
        if let Some(asked) = asked {
            manifests.retain(|(directory, _)| directory == asked);
        }
        let mut found: Vec<_> = manifests
            .iter()
            .map(|(directory, _)| directory.clone())
            .filter(|d| named(d))
            .collect();
        if found.is_empty() {
            found = self.search_manifests(id, base, manifests).await?;
        }
        // Repositories often hold the same skill once for each agent. Two
        // directories with one tree have the same files.
        let trees: BTreeMap<_, _> = entries
            .iter()
            .filter(|e| e.kind == "tree")
            .map(|e| (e.path.as_str(), e.sha.as_str()))
            .collect();
        let mut seen = BTreeSet::new();
        let distinct: Vec<_> = found
            .iter()
            .filter(|directory| {
                trees
                    .get(directory.as_str())
                    .is_none_or(|sha| seen.insert(*sha))
            })
            .cloned()
            .collect();
        match distinct.as_slice() {
            [] => Err(Refusal::new(
                "not-found",
                "The repository, or the stated directory, holds no skill of this name.",
            )),
            [one] => Ok(one.clone()),
            several => Err(Refusal {
                fields: json!({"directories":several.iter().take(20).collect::<Vec<_>>()}),
                ..Refusal::new(
                    "ambiguous",
                    "Several directories hold different skills of this name. Name one as `directory`.",
                )
            }),
        }
    }

    /// The directories whose manifest names the skill.
    async fn search_manifests(
        &self,
        id: &Id,
        base: &str,
        mut manifests: Vec<(String, Entry)>,
    ) -> Result<Vec<String>, Refusal> {
        manifests.retain(|(_, e)| e.size.is_some_and(|size| size <= FILE_BYTES));
        if manifests.len() > MANIFESTS {
            return Err(Refusal::new(
                "not-found",
                format!(
                    "No directory has the skill's name, and the repository has more than {MANIFESTS} skills to look through."
                ),
            ));
        }
        let entries = manifests.into_iter().map(|(_, entry)| entry).collect();
        Ok(self
            .fetch_all(base, entries)
            .await?
            .into_iter()
            .filter(|(_, bytes)| manifest(bytes).is_some_and(|m| m.name == id.skill))
            .map(|(path, _)| match path.rsplit_once('/') {
                Some((directory, _)) => directory.to_owned(),
                None => String::new(),
            })
            .collect())
    }

    /// Fetches a skill at the commit its repository's default branch names
    /// now. Every later request names that commit.
    pub async fn acquire(&self, id: &Id, asked: Option<&str>) -> Result<Fetched, Refusal> {
        let repository = format!(
            "{}/repos/{}/{}",
            self.services.repositories, id.owner, id.repository
        );
        let url = format!("{repository}/commits/HEAD");
        let bytes = fetch(url.clone(), "application/vnd.github.sha", 256, self.reach).await?;
        let commit = std::str::from_utf8(&bytes)
            .ok()
            .map(str::trim)
            .filter(|c| {
                matches!(c.len(), 40 | 64)
                    && c.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
                    && c.bytes().any(|b| b != b'0')
            })
            .ok_or_else(|| unreadable(&url))?
            .to_owned();
        let url = format!("{repository}/git/trees/{commit}?recursive=1");
        let bytes = fetch(url.clone(), JSON, TREE_BYTES, self.reach).await?;
        let tree: Tree = serde_json::from_slice(&bytes).map_err(|_| unreadable(&url))?;
        if tree.truncated {
            return Err(Refusal::new(
                "size",
                "The repository has too many files for the registry to list them all.",
            )
            .at(&url));
        }
        let base = format!(
            "{}/{}/{}/{commit}",
            self.services.files, id.owner, id.repository
        );
        let directory = self
            .locate(id, &base, &tree.tree, asked)
            .await
            .map_err(|r| if r.url.is_none() { r.at(&url) } else { r })?;
        let entries = payload(&tree.tree, &directory).map_err(|r| r.at(&url))?;
        let source = joined(&base, &directory);
        let files = self.fetch_all(&source, entries).await?;
        let m = manifest(&files["SKILL.md"])
            .filter(|m| valid_name(&m.name))
            .ok_or_else(|| {
                Refusal::new(
                    "manifest",
                    "SKILL.md needs a valid name, description and a way to invoke the skill.",
                )
                .at(&source)
            })?;
        if files
            .iter()
            .any(|(path, bytes)| path.starts_with("scripts/") && !text(bytes))
        {
            return Err(Refusal::new("payload", "A script of the skill is not text.").at(&source));
        }
        Ok(Fetched {
            invocation: m.invocation(),
            name: m.name,
            description: clean(&m.description, 2048),
            commit,
            directory,
            source,
            files,
        })
    }
}

fn text(bytes: &[u8]) -> bool {
    std::str::from_utf8(bytes).is_ok_and(|s| !s.contains('\0'))
}

impl Fetched {
    pub fn digests(&self) -> BTreeMap<String, Digest> {
        digests(&self.files)
    }
}

#[test]
fn a_package_can_reach_both_limits_exactly() {
    let mut entries = (0..256)
        .map(|n| Entry {
            path: if n == 0 {
                "SKILL.md".into()
            } else {
                format!("note{n}")
            },
            mode: "100644".into(),
            kind: "blob".into(),
            sha: "x".into(),
            size: Some(64 * 1024),
        })
        .collect::<Vec<_>>();
    assert!(matches!(payload(&entries, ""), Ok(files) if files.len() == 256));
    entries[0].size = Some(64 * 1024 + 1);
    assert!(matches!(payload(&entries,""), Err(r) if r.class == "size"));
}
