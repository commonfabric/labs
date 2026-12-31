//! A bounded index of the profile's skills. Every file is opened from
//! directory handles with links disabled, including during a second read.

use crate::{Settings, fault};
use harness_loop::Fault;
use harness_records::{Digest, Label, ProviderSource, SnapshotProfile};
use rustix::fs::{Dir, Mode, OFlags, openat};
use serde::{Deserialize, Serialize};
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
    pub invocation: Invocation,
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

pub(crate) fn component(name: &str) -> bool {
    !matches!(name, "" | "." | "..")
        && !name.contains(['/', '\\', ':'])
        && !name.chars().any(char::is_control)
}

pub(crate) fn valid_name(name: &str) -> bool {
    name.len() <= 64
        && name.split('-').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
        })
}

pub(crate) fn open(parent: &File, name: &str, directory: bool) -> io::Result<File> {
    if !component(name) {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let mut flags = OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::CLOEXEC | OFlags::NONBLOCK;
    if directory {
        flags |= OFlags::DIRECTORY
    }
    Ok(openat(parent, name, flags, Mode::empty())?.into())
}

pub(crate) fn directory(path: &Path) -> io::Result<File> {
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

type Identity = (u64, u64);

/// A directory and its parents, independent of case and host path aliases.
struct Location {
    id: Identity,
    parents: Vec<Identity>,
}

impl Location {
    fn resolve(path: &Path) -> Result<Self, Fault> {
        let path = path.canonicalize().map_err(|_| invalid())?;
        let identity = |path: &Path| {
            let meta = path.metadata().map_err(|_| invalid())?;
            if !meta.is_dir() {
                return Err(invalid());
            }
            Ok((meta.dev(), meta.ino()))
        };
        Ok(Self {
            id: identity(&path)?,
            parents: path
                .ancestors()
                .skip(1)
                .map(identity)
                .collect::<Result<_, _>>()?,
        })
    }

    /// Requires the resolved skill source to match the link-free directory walk.
    fn skill(path: &Path) -> Result<Self, Fault> {
        let dir = directory(path).map_err(|_| invalid())?;
        let location = Self::resolve(path)?;
        let meta = dir.metadata().map_err(|_| invalid())?;
        if location.id != (meta.dev(), meta.ino()) {
            return Err(invalid());
        }
        Ok(location)
    }

    fn overlaps(&self, other: &Self) -> bool {
        self.id == other.id || self.parents.contains(&other.id) || other.parents.contains(&self.id)
    }
}

/// Keeps both local skills and registry mirrors separate from session data.
fn check_root(root: &Path, home: &Path, work: &Path) -> Result<(), Fault> {
    let root = Location::skill(root)?;
    for path in [home, work] {
        if root.overlaps(&Location::resolve(path)?) {
            return Err(invalid());
        }
    }
    Ok(())
}

pub(crate) fn read(root: &Path, relative: &str) -> io::Result<Vec<u8>> {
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
pub(crate) struct Budget {
    entries: usize,
    bytes: usize,
    #[cfg(test)]
    before_publish: Option<Box<dyn FnOnce() + Send>>,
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

    pub fn scan(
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
pub(crate) struct Manifest {
    pub name: String,
    pub description: String,
    #[serde(default)]
    disable_model_invocation: bool,
    user_invocable: Option<bool>,
}

/// How a skill can be selected through the skills provider.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub(crate) enum Invocation {
    #[default]
    Either,
    Explicit,
    Model,
}

impl Invocation {
    pub fn accepts(self, name: &str, evidence: &[harness_records::PromptEvidence]) -> bool {
        if self == Self::Either {
            return true;
        }
        // The loop supplies only verified commands of this turn. The model
        // cannot select an explicit invocation with a tool argument.
        let digest = Digest::of(format!("/{name}").as_bytes()).to_bytes();
        let named = evidence
            .iter()
            .any(|e| e.influence.0.value_digest == digest);
        named == (self == Self::Explicit)
    }
}

impl Manifest {
    pub fn invocation(&self) -> Invocation {
        if self.disable_model_invocation {
            Invocation::Explicit
        } else if self.user_invocable == Some(false) {
            Invocation::Model
        } else {
            Invocation::Either
        }
    }
}

pub(crate) fn manifest(bytes: &[u8]) -> Option<Manifest> {
    let text = std::str::from_utf8(bytes).ok()?.replace("\r\n", "\n");
    let rest = text.strip_prefix("---\n")?;
    let (yaml, _) = rest.split_once("\n---").filter(|(yaml, body)| {
        yaml.len() <= 65536 && (body.is_empty() || body.starts_with('\n'))
    })?;
    let m: Manifest = serde_yaml_ng::from_str(yaml).ok()?;
    (valid_name(&m.name)
        && !m.description.trim().is_empty()
        && m.description.len() <= 2048
        && (!m.disable_model_invocation || m.user_invocable != Some(false)))
    .then_some(m)
}

fn invalid() -> Fault {
    fault("A skill root, pin, resource or manifest is unavailable or exceeds its bound.")
}

/// Where the profile's sandbox sees `directory`. Any mount that overlaps
/// `area`, which holds the directory, is read-only and carries the label.
pub(crate) fn guest(
    directory: &Path,
    area: &Path,
    profile: &SnapshotProfile,
    label: &Label,
) -> Result<Option<String>, Fault> {
    let sandbox = profile
        .providers
        .iter()
        .any(|p| matches!(&p.source,ProviderSource::BuiltIn{provider,..} if provider=="sandbox"));
    let directory = Location::skill(directory)?;
    let area = Location::skill(area)?;
    let mut guest = None;
    for mount in &profile.mounts {
        let source = Location::resolve(Path::new(&mount.source))?;
        if area.overlaps(&source) {
            if (area.id != directory.id && source.id != directory.id)
                || mount.writable
                || mount.label.as_ref().unwrap_or(&Label::default()) != label
            {
                return Err(fault(
                    "A skill mount must be read-only and carry its source label.",
                ));
            }
            if directory.id == source.id {
                guest = Some(mount.target.clone());
            }
        }
    }
    if sandbox && guest.is_none() {
        return Err(fault(
            "Each skill needs a read-only sandbox mount at its directory.",
        ));
    }
    Ok(guest)
}

impl Skill {
    fn load(path: &Path, budget: &mut Budget, manifest: Manifest) -> Result<Self, Fault> {
        let mut files = BTreeMap::new();
        budget.scan(path, "", &mut files).map_err(|_| invalid())?;
        let digest = Digest::of(&serde_json::to_vec(&files).unwrap());
        Ok(Self {
            directory: path.into(),
            invocation: manifest.invocation(),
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

    /// Verifies the manifest and every resource against the configured pin.
    fn load_pinned(source: &Path, pin: &Pin, budget: &mut Budget) -> Result<Self, Fault> {
        let header = budget.bytes(source, "SKILL.md").map_err(|_| invalid())?;
        let m = manifest(&header)
            .filter(|m| m.name == pin.skill)
            .ok_or_else(invalid)?;
        let skill = Self::load(source, budget, m)?;
        if skill.digest != pin.digest || skill.files.get("SKILL.md") != Some(&Digest::of(&header)) {
            return Err(invalid());
        }
        Ok(skill)
    }

    // A configured registry is a local mirror indexed by immutable commit.
    // Only the files whose manifest hashes to the configured pin are installed.
    fn acquire(pin: &Pin, home: &Path, work: &Path, budget: &mut Budget) -> Result<Self, Fault> {
        if !valid_name(&pin.skill)
            || !matches!(pin.commit.len(), 40 | 64)
            || !pin.commit.bytes().all(|b| b.is_ascii_hexdigit())
            || pin.commit.bytes().all(|b| b == b'0')
        {
            return Err(invalid());
        }
        check_root(&pin.registry, home, work)?;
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
        let mut skill = Self::load_pinned(&source, pin, budget)?;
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
            #[cfg(test)]
            if let Some(before_publish) = budget.before_publish.take() {
                before_publish();
            }
            match fs::rename(stage.path(), &target) {
                Ok(()) => {
                    let _ = stage.keep();
                }
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
                    ) || target.exists() =>
                {
                    // Another session published first. The index already accounts
                    // for this pin, so bound the second scan independently.
                    skill = Self::load_pinned(&target, pin, &mut Budget::default())?;
                }
                Err(_) => return Err(invalid()),
            }
        }
        skill.directory = target;
        skill.commit = Some(pin.commit.clone());
        Ok(skill)
    }

    fn mount(&mut self, profile: &SnapshotProfile, label: &Label) -> Result<(), Fault> {
        self.guest = guest(&self.directory, &self.directory, profile, label)?;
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
                let skill = Skill::acquire(pin, home, work, &mut budget)?;
                if registry.skills.insert(pin.skill.clone(), skill).is_some() {
                    return Err(invalid());
                }
            }
        }
        for root in &settings.roots {
            check_root(root, home, work)?;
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
        let skills = self
            .skills
            .iter()
            .filter(|(_, skill)| skill.invocation != Invocation::Explicit)
            .map(|(name, skill)| skill.summary(name))
            .collect::<Vec<_>>();
        json!({"skills":skills,"diagnostics":self.diagnostics})
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    const HEADER: &str = "---\r\nname: starter\r\ndescription: >-\r\n  Feed\r\n  the starter\r\nallowed-tools: [extra]\r\n---\r\nText";

    fn profile() -> SnapshotProfile {
        let mut profile: SnapshotProfile =
            serde_json::from_str(include_str!("../../kit/scenarios/profiles/child.json")).unwrap();
        profile.skills = vec!["starter".into()];
        profile
    }

    fn pin_at(registry: PathBuf) -> Pin {
        let commit = "ab".repeat(20);
        let source = registry.join(&commit).join("starter");
        fs::create_dir_all(&source).unwrap();
        fs::write(source.join("SKILL.md"), HEADER).unwrap();
        let files = json!({"SKILL.md": Digest::of(HEADER.as_bytes())});
        Pin {
            registry,
            commit,
            skill: "starter".into(),
            digest: Digest::of(&serde_json::to_vec(&files).unwrap()),
        }
    }

    #[test]
    fn discovery_excludes_home_and_work_through_aliases_in_both_directions() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let mut profile = profile();
        profile.providers.clear();
        profile.mounts.clear();
        for name in ["home", "work"] {
            fs::create_dir_all(base.join(name).join("skills")).unwrap();
        }
        let discover = |root: PathBuf, home: PathBuf, work: PathBuf| {
            let settings = serde_json::from_value(json!({"roots":[root]})).unwrap();
            Registry::discover(&settings, &profile, &home, &work, &Label::default())
        };
        let home = base.join("home");
        let work = base.join("work");
        let alias = base.join("alias");
        symlink(&base, &alias).unwrap();
        let separate = base.join("separate");
        fs::create_dir(&separate).unwrap();
        assert!(discover(separate, home.clone(), work.clone()).is_ok());
        assert!(discover(alias.join("separate"), home.clone(), work.clone()).is_err());
        assert!(discover(home.join("skills"), alias.join("home"), work.clone()).is_err());
        assert!(discover(work.clone(), home.clone(), alias.join("work/skills")).is_err());
        if base.join("HOME").is_dir() {
            assert!(discover(base.join("HOME/skills"), home.clone(), work.clone()).is_err());
            assert!(discover(base.join("WORK"), home, work.join("skills")).is_err());
        }
    }

    #[test]
    fn pinned_registries_must_be_outside_home_and_work() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let home = base.join("home");
        let work = base.join("work");
        fs::create_dir(&home).unwrap();
        fs::create_dir(&work).unwrap();
        let mut profile = profile();
        profile.providers.clear();
        profile.mounts.clear();
        let mut mirrors = vec![home.join("mirror"), work.join("mirror"), base.clone()];
        if base.join("HOME").is_dir() {
            mirrors.push(base.join("HOME/mirror"));
        }
        for registry in mirrors {
            let settings = Settings {
                roots: vec![],
                pins: vec![pin_at(registry)],
                host_scripts: BTreeMap::new(),
                acquired: None,
            };
            assert!(
                Registry::discover(&settings, &profile, &home, &work, &Label::default()).is_err()
            );
            assert!(!home.join("skills").exists());
        }
    }

    fn mounted_skill(base: &Path) -> Skill {
        let path = base.join("skills/starter");
        fs::create_dir_all(path.join("scripts")).unwrap();
        fs::write(path.join("SKILL.md"), HEADER).unwrap();
        Skill::load(
            &path,
            &mut Budget::default(),
            manifest(HEADER.as_bytes()).unwrap(),
        )
        .unwrap()
    }

    #[test]
    fn mount_rejects_writable_or_mislabeled_aliases_at_any_depth() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let mut skill = mounted_skill(&base);
        let mut profile = profile();
        profile.providers.clear();
        let private: Label = serde_json::from_value(json!({
            "confidentiality":[[{"user":"ada"}]], "integrity":[]
        }))
        .unwrap();
        let mut aliases = vec![base.join("alias")];
        symlink(base.join("skills"), &aliases[0]).unwrap();
        if base.join("SKILLS").is_dir() {
            aliases.push(base.join("SKILLS"));
        }
        for alias in aliases {
            for source in [
                alias.clone(),
                alias.join("starter"),
                alias.join("starter/scripts"),
            ] {
                profile.mounts[0].source = source.display().to_string();
                profile.mounts[0].writable = true;
                assert!(skill.mount(&profile, &Label::default()).is_err());
                profile.mounts[0].writable = false;
                assert!(skill.mount(&profile, &private).is_err());
            }
        }
    }

    #[test]
    fn mount_accepts_an_exact_read_only_alias_for_the_sandbox() {
        let temp = tempfile::tempdir_in("/tmp").unwrap();
        let base = temp.path().canonicalize().unwrap();
        let mut skill = mounted_skill(&base);
        let mut profile = profile();
        profile.mounts[0].writable = false;
        let mut source = temp.path().join("skills/starter");
        if source == skill.directory {
            source = base.join("alias");
            symlink(&skill.directory, &source).unwrap();
        }
        profile.mounts[0].source = source.display().to_string();
        skill.mount(&profile, &Label::default()).unwrap();
        assert_eq!(skill.guest.as_deref(), Some("/workspace"));
    }

    #[test]
    fn concurrent_acquisitions_verify_the_same_installation() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let pin = pin_at(base.join("mirror"));
        let home = base.join("home");
        fs::create_dir(&home).unwrap();
        let ready = std::sync::Arc::new(std::sync::Barrier::new(2));
        let acquire = || {
            let ready = ready.clone();
            let mut budget = Budget {
                before_publish: Some(Box::new(move || {
                    ready.wait();
                })),
                ..Budget::default()
            };
            Skill::acquire(&pin, &home, &home, &mut budget)
        };
        std::thread::scope(|scope| {
            let first = scope.spawn(acquire);
            let second = scope.spawn(acquire);
            for thread in [first, second] {
                let skill = thread.join().unwrap().unwrap();
                assert_eq!(skill.digest, pin.digest);
                assert_eq!(skill.resource("SKILL.md").unwrap().0, HEADER.as_bytes());
            }
        });
        assert_eq!(fs::read_dir(home.join("skills")).unwrap().count(), 1);
        let cached = Skill::acquire(&pin, &home, &home, &mut Budget::default()).unwrap();
        assert_eq!(cached.digest, pin.digest);
        assert!(Skill::acquire(&pin, &home, &pin.registry, &mut Budget::default()).is_err());
    }

    #[test]
    fn a_conflicting_installation_must_match_the_pin() {
        let temp = tempfile::tempdir().unwrap();
        let base = temp.path().canonicalize().unwrap();
        let pin = pin_at(base.join("mirror"));
        let home = base.join("home");
        fs::create_dir(&home).unwrap();
        let target = home.join("skills").join(pin.digest.as_str());
        let mut budget = Budget {
            before_publish: Some(Box::new(move || {
                fs::create_dir(&target).unwrap();
                fs::write(target.join("SKILL.md"), HEADER.replace("Feed", "Other")).unwrap();
            })),
            ..Budget::default()
        };
        assert!(Skill::acquire(&pin, &home, &home, &mut budget).is_err());
    }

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
                &HEADER.replace(
                    "allowed-tools: [extra]",
                    "user-invocable: false\ndisable-model-invocation: true",
                ),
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
                        ..Budget::default()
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
        fs::create_dir(&home).unwrap();
        assert!(Skill::acquire(&pin, &home, &home, &mut Budget::default()).is_err());
        let local = Skill::load(
            &source,
            &mut Budget::default(),
            manifest(HEADER.as_bytes()).unwrap(),
        )
        .unwrap();
        pin.digest = local.digest;
        let installed = Skill::acquire(&pin, &home, &home, &mut Budget::default()).unwrap();
        assert!(!installed.approved(path, &Digest::of(b"feed")));
        assert_eq!(installed.resource(path).unwrap().0, b"feed");
        fs::write(installed.directory.join(path), "changed").unwrap();
        assert!(installed.resource(path).is_none());
        pin.commit = "main".into();
        assert!(Skill::acquire(&pin, &home, &home, &mut Budget::default()).is_err());
    }
}
