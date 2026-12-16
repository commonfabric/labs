//! A bounded index of the profile's skills. Every file is opened from
//! directory handles with links disabled, including during a second read.

use crate::{Settings, fault};
use harness_loop::Fault;
use harness_records::{Digest, Label, ProviderSource, SnapshotProfile};
use rustix::fs::{Dir, Mode, OFlags, openat};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    fs::{self, File},
    io::{self, Read},
    os::unix::fs::MetadataExt,
    path::{Path, PathBuf},
};

const FILE_BYTES: u64 = 1_000_000;
const ENTRIES: usize = 4000;
const TOTAL: usize = 32_000_000;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Pin {
    registry: PathBuf,
    commit: String,
    skill: String,
    digest: Digest,
}

pub(crate) struct Skill {
    directory: PathBuf,
    description: String,
    files: BTreeMap<String, Digest>,
    digest: Digest,
    commit: Option<String>,
    guest: Option<String>,
}

#[derive(Default)]
pub(crate) struct Registry {
    pub skills: BTreeMap<String, Skill>,
    diagnostics: Vec<&'static str>,
}

fn component(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

fn valid_name(name: &str) -> bool {
    name.len() <= 64
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

fn open(parent: &File, name: &str, directory: bool) -> io::Result<File> {
    if !component(name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    if directory {
        flags |= OFlags::DIRECTORY
    }
    Ok(openat(parent, name, flags, Mode::empty())?.into())
}

fn directory(path: &Path) -> io::Result<File> {
    let mut dir = File::open("/")?;
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    for name in path.iter().skip(1) {
        dir = open(
            &dir,
            name.to_str().ok_or(io::ErrorKind::InvalidInput)?,
            true,
        )?;
    }
    Ok(dir)
}

fn read(root: &Path, relative: &str) -> io::Result<Vec<u8>> {
    let mut dir = directory(root)?;
    let mut parts = relative.split('/').peekable();
    while let Some(name) = parts.next() {
        if parts.peek().is_some() {
            dir = open(&dir, name, true)?;
            continue;
        }
        let file = open(&dir, name, false)?;
        let meta = file.metadata()?;
        if !meta.is_file() || meta.nlink() != 1 || meta.len() > FILE_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let mut bytes = Vec::new();
        file.take(FILE_BYTES + 1).read_to_end(&mut bytes)?;
        if bytes.len() as u64 > FILE_BYTES {
            return Err(io::ErrorKind::InvalidData.into());
        }
        return Ok(bytes);
    }
    Err(io::ErrorKind::InvalidInput.into())
}

#[derive(Default)]
struct Budget {
    entries: usize,
    bytes: usize,
}

impl Budget {
    fn names(&mut self, dir: &File) -> io::Result<Vec<String>> {
        let mut names = Vec::new();
        for entry in Dir::read_from(dir)? {
            let entry = entry?;
            let name = entry
                .file_name()
                .to_str()
                .map_err(|_| io::ErrorKind::InvalidData)?;
            if matches!(name, "." | "..") {
                continue;
            }
            self.entries += 1;
            if self.entries > ENTRIES || !component(name) {
                return Err(io::ErrorKind::InvalidData.into());
            }
            names.push(name.to_owned());
        }
        names.sort();
        Ok(names)
    }

    fn bytes(&mut self, root: &Path, path: &str) -> io::Result<Vec<u8>> {
        if self.bytes >= TOTAL {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let data = read(root, path)?;
        self.bytes += data.len();
        if self.bytes > TOTAL {
            return Err(io::ErrorKind::InvalidData.into());
        }
        Ok(data)
    }

    fn scan(
        &mut self,
        root: &Path,
        sub: &str,
        files: &mut BTreeMap<String, Digest>,
    ) -> io::Result<()> {
        if sub.matches('/').count() > 8 {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let dir = directory(&root.join(sub))?;
        for name in self.names(&dir)? {
            let path = format!("{sub}{name}");
            if open(&dir, &name, true).is_ok() {
                self.scan(root, &format!("{path}/"), files)?;
            } else {
                let bytes = self.bytes(root, &path)?;
                files.insert(path, Digest::of(&bytes));
            }
        }
        Ok(())
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct Manifest {
    name: String,
    description: String,
    #[serde(default)]
    disable_model_invocation: bool,
    user_invocable: Option<bool>,
}

fn manifest(bytes: &[u8]) -> Option<Manifest> {
    let text = std::str::from_utf8(bytes).ok()?.replace("\r\n", "\n");
    let rest = text.strip_prefix("---\n")?;
    let (yaml, _) = rest.split_once("\n---").filter(|(yaml, body)| {
        yaml.len() <= 65536 && (body.is_empty() || body.starts_with('\n'))
    })?;
    let m: Manifest = serde_yaml_ng::from_str(yaml).ok()?;
    (valid_name(&m.name)
        && !m.description.trim().is_empty()
        && m.description.len() <= 2048
        && !m.disable_model_invocation
        && m.user_invocable != Some(false))
    .then_some(m)
}

fn invalid() -> Fault {
    fault("A skill root, pin, resource or manifest is unavailable or exceeds its bound.")
}

impl Skill {
    fn load(path: &Path, budget: &mut Budget, manifest: Manifest) -> Result<Self, Fault> {
        let mut files = BTreeMap::new();
        budget.scan(path, "", &mut files).map_err(|_| invalid())?;
        let digest = Digest::of(&serde_json::to_vec(&files).unwrap());
        Ok(Self {
            directory: path.into(),
            description: manifest.description,
            files,
            digest,
            commit: None,
            guest: None,
        })
    }

    pub fn resource(&self, path: &str) -> Option<(Vec<u8>, bool)> {
        let expected = self.files.get(path)?;
        let bytes = read(&self.directory, path).ok()?;
        let changed = Digest::of(&bytes) != *expected;
        (!changed || self.commit.is_none()).then_some((bytes, changed))
    }

    // A configured registry is a local mirror indexed by immutable commit.
    // Only the files whose manifest hashes to the configured pin are installed.
    fn acquire(pin: &Pin, home: &Path, budget: &mut Budget) -> Result<Self, Fault> {
        if !valid_name(&pin.skill)
            || !matches!(pin.commit.len(), 40 | 64)
            || !pin.commit.bytes().all(|b| b.is_ascii_hexdigit())
            || pin.commit.bytes().all(|b| b == b'0')
        {
            return Err(invalid());
        }
        let store = home.join("skills");
        fs::create_dir_all(&store).map_err(|_| invalid())?;
        directory(&store).map_err(|_| invalid())?;
        let target = store.join(pin.digest.as_str());
        let installed = target.exists();
        let source = if installed {
            target.clone()
        } else {
            pin.registry.join(&pin.commit).join(&pin.skill)
        };
        let header = budget.bytes(&source, "SKILL.md").map_err(|_| invalid())?;
        let m = manifest(&header)
            .filter(|m| m.name == pin.skill)
            .ok_or_else(invalid)?;
        let mut skill = Self::load(&source, budget, m)?;
        if skill.digest != pin.digest || skill.files.get("SKILL.md") != Some(&Digest::of(&header)) {
            return Err(invalid());
        }
        if !installed {
            let stage = tempfile::tempdir_in(&store).map_err(|_| invalid())?;
            for path in skill.files.keys() {
                let (bytes, false) = skill.resource(path).ok_or_else(invalid)? else {
                    return Err(invalid());
                };
                let dest = stage.path().join(path);
                fs::create_dir_all(dest.parent().unwrap()).map_err(|_| invalid())?;
                fs::write(dest, bytes).map_err(|_| invalid())?;
            }
            fs::rename(stage.path(), &target).map_err(|_| invalid())?;
        }
        skill.directory = target;
        skill.commit = Some(pin.commit.clone());
        Ok(skill)
    }

    fn mount(&mut self, profile: &SnapshotProfile, label: &Label) -> Result<(), Fault> {
        let sandbox = profile.providers.iter().any(
            |p| matches!(&p.source,ProviderSource::BuiltIn{provider,..} if provider=="sandbox"),
        );
        for mount in &profile.mounts {
            let source = Path::new(&mount.source);
            if self.directory.starts_with(source) || source.starts_with(&self.directory) {
                if mount.writable || mount.label.as_ref().unwrap_or(&Label::default()) != label {
                    return Err(fault(
                        "A skill mount must be read-only and carry its source label.",
                    ));
                }
                if self.directory == source {
                    self.guest = Some(mount.target.clone());
                }
            }
        }
        if sandbox && self.guest.is_none() {
            return Err(fault(
                "Each skill needs a read-only sandbox mount at its directory.",
            ));
        }
        Ok(())
    }

    pub fn approved(&self, path: &str, digest: &Digest) -> bool {
        self.commit.is_none()
            && path.starts_with("scripts/")
            && self.files.get(path) == Some(digest)
    }

    pub fn kind(path: &str) -> &'static str {
        match path.split_once('/').map(|(kind, _)| kind) {
            Some("references") => "reference",
            Some("assets") => "asset",
            Some("templates") => "template",
            Some("scripts") => "script",
            _ => "other",
        }
    }

    pub fn summary(&self, name: &str) -> Value {
        json!({"name":name,"description":self.description,"digest":self.digest,"commit":self.commit,"sandbox":self.guest})
    }
}

impl Registry {
    pub fn discover(
        settings: &Settings,
        profile: &SnapshotProfile,
        home: &Path,
        work: &Path,
        label: &Label,
    ) -> Result<Self, Fault> {
        let mut registry = Self::default();
        let mut budget = Budget::default();
        for pin in &settings.pins {
            if profile.skills.contains(&pin.skill) {
                let skill = Skill::acquire(pin, home, &mut budget)?;
                if registry.skills.insert(pin.skill.clone(), skill).is_some() {
                    return Err(invalid());
                }
            }
        }
        for root in &settings.roots {
            if [home, work]
                .iter()
                .any(|p| root.starts_with(p) || p.starts_with(root))
            {
                return Err(invalid());
            }
            registry.visit(root, 0, &profile.skills, &mut budget)?;
        }
        for skill in registry.skills.values_mut() {
            skill.mount(profile, label)?;
        }
        Ok(registry)
    }

    fn visit(
        &mut self,
        path: &Path,
        depth: usize,
        allowed: &[String],
        budget: &mut Budget,
    ) -> Result<(), Fault> {
        let dir = directory(path).map_err(|_| invalid())?;
        let bytes = match budget.bytes(path, "SKILL.md") {
            Ok(bytes) => bytes,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if depth < 6 {
                    for name in budget.names(&dir).map_err(|_| invalid())? {
                        if !matches!(name.as_str(), ".git" | "node_modules")
                            && open(&dir, &name, true).is_ok()
                        {
                            self.visit(&path.join(name), depth + 1, allowed, budget)?;
                        }
                    }
                }
                return Ok(());
            }
            Err(_) => {
                self.diagnostics.push("Unavailable manifest.");
                return Ok(());
            }
        };
        let Some(m) = manifest(&bytes) else {
            self.diagnostics.push("Invalid or disabled manifest.");
            return Ok(());
        };
        if !allowed.contains(&m.name) {
            return Ok(());
        }
        if self.skills.contains_key(&m.name) {
            self.diagnostics.push("Duplicate skill name.");
            return Ok(());
        }
        if path.file_name().and_then(|name| name.to_str()) != Some(&m.name) {
            self.diagnostics.push("Directory and skill names differ.");
        }
        let key = m.name.clone();
        let skill = Skill::load(path, budget, m)?;
        if skill.files.get("SKILL.md") != Some(&Digest::of(&bytes)) {
            return Err(invalid());
        }
        self.skills.insert(key, skill);
        Ok(())
    }

    pub fn catalog(&self) -> Value {
        json!({"skills":self.skills.iter().map(|(name,skill)|skill.summary(name)).collect::<Vec<_>>(),"diagnostics":self.diagnostics})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const HEADER: &str = "---\r\nname: starter\r\ndescription: >-\r\n  Feed\r\n  the starter\r\nallowed-tools: [extra]\r\n---\r\nText";

    #[test]
    fn discovery_is_bounded_ordered_and_explicit() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        for (name, header) in [
            ("a/category/starter", HEADER),
            ("b", &HEADER.replace("Feed", "Other")),
            ("c", &HEADER.replace("starter", "hidden")),
            (
                "disabled",
                &HEADER.replace("allowed-tools: [extra]", "user-invocable: false"),
            ),
            ("missing", "---\nname: missing\n---\n"),
            ("malformed", "---\nname: bad--name\ndescription: bad\n---\n"),
        ] {
            let path = root.join(name);
            fs::create_dir_all(&path).unwrap();
            fs::write(path.join("SKILL.md"), header).unwrap();
        }
        let mut registry = Registry::default();
        registry
            .visit(
                &root,
                0,
                &["starter".into(), "missing".into()],
                &mut Budget::default(),
            )
            .unwrap();
        assert_eq!(registry.skills.len(), 1);
        assert_eq!(registry.skills["starter"].description, "Feed the starter");
        assert_eq!(registry.diagnostics.len(), 4);
        assert!(
            registry
                .visit(
                    &root,
                    0,
                    &[],
                    &mut Budget {
                        entries: ENTRIES,
                        bytes: 0
                    }
                )
                .is_err()
        );
    }

    #[test]
    fn no_link_or_oversized_file_enters_the_index() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let path = root.join("bread");
        fs::create_dir(&path).unwrap();
        fs::write(path.join("SKILL.md"), HEADER).unwrap();
        fs::write(root.join("outside"), "private").unwrap();
        let file = path.join("escape");
        symlink(root.join("outside"), &file).unwrap();
        assert!(
            Skill::load(
                &path,
                &mut Budget::default(),
                manifest(HEADER.as_bytes()).unwrap()
            )
            .is_err()
        );
        fs::remove_file(&file).unwrap();
        File::create(&file)
            .unwrap()
            .set_len(FILE_BYTES + 1)
            .unwrap();
        assert!(
            Skill::load(
                &path,
                &mut Budget::default(),
                manifest(HEADER.as_bytes()).unwrap()
            )
            .is_err()
        );
    }

    #[test]
    fn a_pin_covers_every_resource_and_grants_no_host_execution() {
        let temp = tempfile::tempdir().unwrap();
        let root = temp.path().canonicalize().unwrap();
        let mut pin = Pin {
            registry: root.join("mirror"),
            commit: "ab".repeat(20),
            skill: "starter".into(),
            digest: Digest::of(b"wrong"),
        };
        let source = pin.registry.join(&pin.commit).join(&pin.skill);
        fs::create_dir_all(source.join("scripts")).unwrap();
        fs::write(source.join("SKILL.md"), HEADER).unwrap();
        let path = "scripts/feed.sh";
        fs::write(source.join(path), "feed").unwrap();
        let home = root.join("home");
        assert!(Skill::acquire(&pin, &home, &mut Budget::default()).is_err());
        let local = Skill::load(
            &source,
            &mut Budget::default(),
            manifest(HEADER.as_bytes()).unwrap(),
        )
        .unwrap();
        pin.digest = local.digest;
        let installed = Skill::acquire(&pin, &home, &mut Budget::default()).unwrap();
        assert!(!installed.approved(path, &Digest::of(b"feed")));
        assert_eq!(installed.resource(path).unwrap().0, b"feed");
        fs::write(installed.directory.join(path), "changed").unwrap();
        assert!(installed.resource(path).is_none());
        pin.commit = "main".into();
        assert!(Skill::acquire(&pin, &home, &mut Budget::default()).is_err());
    }
}
