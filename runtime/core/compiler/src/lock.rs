//! Permanent declaration IDs and the version 1 JSON lock contract.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use commonfabric_core_ir::plan::{ExportFieldId, InputId, LineageId, RelationId, SiteId, UiTarget};
use commonfabric_core_verify::upgrade::{LockScope, LockSnapshot};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LockMode {
    /// The lock may not change. The source can be another than the one that the
    /// lock was made from.
    Check,

    /// Deterministic lineage for reproducible fixture builds.
    Init,

    Update,

    /// Caller-supplied fresh identity for an independent initial save (LIFE-57).
    InitWithLineage([u8; 32]),

    /// The lock was made from exactly this source, and it may not change. Only
    /// a caller that knows both to belong together can use this mode. It also
    /// accepts a lock that numbers sites by their order (PLAN-12).
    Stored,

    /// Like `Stored`, but the result has a name for each site that the lock
    /// numbers by its order. The site keeps its identifier. If the lock has two
    /// numbers for it, the other identifier is retired.
    NameSites,
}

impl LockMode {
    /// Returns true if every declaration must have its number in the lock.
    pub fn keeps_numbers(self) -> bool {
        matches!(self, Self::Check | Self::Stored | Self::NameSites)
    }
}

/// Active names and permanent reservations within one scope.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Namespace {
    #[serde(deserialize_with = "unique", serialize_with = "ordered")]
    pub active: BTreeMap<String, u32>,
    pub retired: Vec<u32>,
}

impl Namespace {
    fn retire(&mut self, id: u32) {
        self.retired.push(id);
        self.retired.sort_unstable();
    }
}

/// Field scopes survive retirement of the owning relation.
#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct PlanLock {
    pub version: u32,
    pub lineage: String,
    pub relations: Namespace,
    #[serde(deserialize_with = "unique")]
    pub fields: BTreeMap<u32, Namespace>,
    pub derived_sites: Namespace,
    pub handlers: Namespace,
    pub views: Namespace,
    pub templates: Namespace,
    pub exports: Namespace,
    pub policies: Namespace,
}

// JSON.stringify enumerates array indices first, then other keys in insertion order.
fn name_order(name: &str) -> (u32, &str) {
    let index = name.parse::<u32>().ok().filter(|n| n.to_string() == name);
    (index.unwrap_or(u32::MAX), name)
}

fn ordered<S: Serializer>(names: &BTreeMap<String, u32>, serializer: S) -> Result<S::Ok, S::Error> {
    let mut pairs: Vec<_> = names.iter().collect();
    pairs.sort_by_key(|(name, _)| name_order(name));
    serializer.collect_map(pairs)
}

/// Rejects duplicate decoded keys before a map can overwrite the first value.
fn unique<'de, D, K, V>(d: D) -> Result<BTreeMap<K, V>, D::Error>
where
    D: Deserializer<'de>,
    K: Ord + Deserialize<'de>,
    V: Deserialize<'de>,
{
    struct Unique<K, V>(std::marker::PhantomData<(K, V)>);
    impl<'de, K: Ord + Deserialize<'de>, V: Deserialize<'de>> de::Visitor<'de> for Unique<K, V> {
        type Value = BTreeMap<K, V>;
        fn expecting(&self, f: &mut fmt::Formatter) -> fmt::Result {
            f.write_str("unique lock entries")
        }
        fn visit_map<A: de::MapAccess<'de>>(self, mut map: A) -> Result<Self::Value, A::Error> {
            let mut entries = BTreeMap::new();
            while let Some((key, value)) = map.next_entry()? {
                if entries.insert(key, value).is_some() {
                    return Err(de::Error::custom("duplicate lock key"));
                }
            }
            Ok(entries)
        }
    }
    d.deserialize_map(Unique(std::marker::PhantomData))
}

/// Stable declaration paths supplied by lowering. Repeated names are errors.
#[derive(Default, Debug)]
pub struct Declarations {
    pub relations: Vec<(String, Vec<String>)>,
    pub derived_sites: Vec<String>,
    pub handlers: Vec<String>,
    pub views: Vec<String>,
    pub templates: Vec<String>,
    pub exports: Vec<String>,
    pub policies: Vec<String>,

    /// The sites that the lock numbers by their order, with their names, for
    /// `NameSites`. A rename applies to everything that the site declares.
    pub renames: Vec<(String, String)>,
}

/// An explicit decision for a removal paired with an addition (LIFE-3).
#[derive(Clone, Default, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Edits {
    pub renames: Vec<(String, String)>,
    pub retire: Vec<String>,
}

#[derive(Default, Debug, PartialEq, Eq)]
pub struct Diff {
    pub added: Vec<(String, String, u32)>,
    pub retired: Vec<(String, String, u32)>,
    pub renamed: Vec<(String, String, String, u32)>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum LockError {
    Invalid(String),
    Changes(Diff),
    Ambiguous {
        section: String,
        missing: Vec<String>,
        added: Vec<String>,
    },
}

impl From<serde_json::Error> for LockError {
    fn from(e: serde_json::Error) -> Self {
        Self::Invalid(e.to_string())
    }
}

fn require(ok: bool, reason: &str) -> Result<(), LockError> {
    if ok {
        Ok(())
    } else {
        Err(LockError::Invalid(reason.into()))
    }
}

/// Collects modules reachable through imports from the requested entry.
pub(crate) fn reachable<'a>(analysis: &'a crate::Analysis, entry: &'a str) -> BTreeSet<&'a str> {
    let mut seen = BTreeSet::new();
    let mut pending = vec![entry];

    while let Some(file) = pending.pop() {
        if !seen.insert(file) {
            continue;
        }
        if let Some(module) = analysis.get(file) {
            pending.extend(module.imports.iter().map(String::as_str));
        }
    }
    seen
}

/// Numbers an input of a contract by its name, so that it keeps its number when
/// other inputs are bound.
pub(crate) fn contract_input(name: &str) -> ExportFieldId {
    let hash = Sha256::digest(name.as_bytes());
    ExportFieldId(u32::from_be_bytes([hash[0], hash[1], hash[2], hash[3]]))
}

/// Derives a deterministic lineage from the names of reachable pattern
/// bindings. Use `InitWithLineage` for independent saves.
pub fn default_lineage(analysis: &crate::Analysis, entry: &str) -> String {
    let mut names: Vec<&String> = reachable(analysis, entry)
        .into_iter()
        .filter_map(|file| analysis.get(file))
        .flat_map(|module| &module.pattern_names)
        .collect();
    names.sort_unstable();
    let bytes = serde_json::to_vec(&names).expect("strings serialize to JSON");
    format!("{:x}", Sha256::digest(bytes))
}

pub(crate) fn interface_name(key: &str) -> bool {
    key.starts_with("event:") || key.starts_with("principal:")
}

impl PlanLock {
    /// Structural argument rows have ordinal IDs. Recover the source fields in
    /// the same sorted order as handler lowering, separately for each verb.
    pub fn verb_fields(&self) -> BTreeMap<u32, Vec<String>> {
        let mut result = BTreeMap::<u32, Vec<String>>::new();
        for (key, name) in self.named_exports("event:") {
            result.entry(key).or_default().push(name);
        }
        for names in result.values_mut() {
            names.sort();
        }
        result
    }

    /// Returns the number of a named input of the entry pattern.
    pub fn entry_input(&self, name: &str) -> Option<u32> {
        let mut ids = self.exports.active.iter().filter_map(|(path, &id)| {
            let (_, field) = path.strip_prefix("input:entry#")?.split_once('.')?;
            (field == name).then_some(id)
        });
        let id = ids.next()?;
        ids.next().is_none().then_some(id)
    }

    /// Returns a required principal input on the entry pattern.
    pub fn principal_input(&self, name: &str) -> Option<u32> {
        self.named_exports("principal:")
            .find_map(|(id, field)| (field == name).then_some(id))
    }

    fn named_exports(&self, prefix: &'static str) -> impl Iterator<Item = (u32, String)> {
        self.exports.active.keys().filter_map(move |key| {
            let (path, field) =
                serde_json::from_str::<(String, String)>(key.strip_prefix(prefix)?).ok()?;
            Some((*self.exports.active.get(&path)?, field))
        })
    }

    /// Finds an input of `pattern` by the number that it has in a contract.
    pub fn contract_input(&self, pattern: &str, id: ExportFieldId) -> Option<InputId> {
        let prefix = format!("input:{pattern}.");
        let mut inputs = self.exports.active.iter();
        inputs.find_map(|(name, &number)| {
            let found = contract_input(name.strip_prefix(&prefix)?) == id;
            found.then_some(InputId(number))
        })
    }

    /// Validates an externally supplied lineage before assigning any names.
    pub fn new(lineage: String) -> Result<Self, LockError> {
        let mut lock = Self {
            version: 1,
            lineage,
            relations: Namespace::default(),
            fields: BTreeMap::new(),
            derived_sites: Namespace::default(),
            handlers: Namespace::default(),
            views: Namespace::default(),
            templates: Namespace::default(),
            exports: Namespace::default(),
            policies: Namespace::default(),
        };
        lock.normalize()?;
        Ok(lock)
    }

    /// Reads a version 1 lock, preserving every reservation.
    pub fn parse(json: &str) -> Result<Self, LockError> {
        // Serde also accepts positional arrays for structs. JSON locks
        // require named objects even though the binary transport uses tuples.
        let shape: serde_json::Value = serde_json::from_str(json)?;
        require(
            shape.as_object().is_some_and(|o| {
                o.iter().all(|(key, value)| match key.as_str() {
                    "version" | "lineage" => true,
                    "fields" => value
                        .as_object()
                        .is_some_and(|fields| fields.values().all(|ns| ns.is_object())),
                    _ => value.is_object(),
                })
            }),
            "expected lock and namespace objects",
        )?;
        let mut lock: Self = serde_json::from_str(json)?;
        lock.normalize()?;
        Ok(lock)
    }

    /// Resolve the entry export through the view namespace. Export and
    /// view IDs are distinct permanent reservations in a version 1 lock.
    pub fn root_view_id(&self) -> Option<u32> {
        self.exports.active.keys().find_map(|key| {
            self.views
                .active
                .get(key.strip_prefix("root-view:")?)
                .copied()
        })
    }

    /// Selects the web presentation of a declaration without changing its default reservation.
    pub fn web_view_id(&self, root: &str) -> Option<u32> {
        [UiTarget::WEB, "[UI]"]
            .into_iter()
            .find_map(|key| self.views.active.get(&format!("{root}.{key}")).copied())
    }

    /// Writes two-space JSON and one terminal newline.
    pub fn to_json(&self) -> Result<String, LockError> {
        let mut lock = self.clone();
        lock.normalize()?;
        Ok(serde_json::to_string_pretty(&lock)? + "\n")
    }

    /// Returns the wire identity of an active allocation or application site.
    pub fn site_id(&self, path: &str) -> Result<SiteId, LockError> {
        let id = self
            .derived_sites
            .active
            .get(path)
            .ok_or_else(|| LockError::Invalid("missing site".into()))?;
        Ok(SiteId(
            Sha256::digest(serde_json::to_vec(&("CRPL site v1", &self.lineage, id))?).into(),
        ))
    }

    /// Checks a repository or save baseline, including reservations no
    /// longer visible in the source (LIFE-2, LIFE-56).
    pub fn check_extends(&self, base: &PlanLock) -> Result<(), LockError> {
        self.upgrade_snapshot()?
            .check_extends(&base.upgrade_snapshot()?)
            .map_err(|_| LockError::Invalid("lock does not extend the baseline".into()))
    }

    /// Projects the validated bundle lock into the verifier's native input.
    pub fn upgrade_snapshot(&self) -> Result<LockSnapshot<'_>, LockError> {
        self.clone().normalize()?;
        let mut lineage = [0; 32];
        for (index, byte) in lineage.iter_mut().enumerate() {
            *byte = u8::from_str_radix(&self.lineage[2 * index..2 * index + 2], 16)
                .map_err(|_| LockError::Invalid("invalid lineage".into()))?;
        }
        let scopes = [
            (LockScope::Relation, &self.relations),
            (LockScope::Site, &self.derived_sites),
            (LockScope::Handler, &self.handlers),
            (LockScope::View, &self.views),
            (LockScope::Template, &self.templates),
            (LockScope::Export, &self.exports),
            (LockScope::Policy, &self.policies),
        ];
        let fields = self
            .fields
            .iter()
            .map(|(&id, namespace)| (LockScope::Fields(RelationId(id)), namespace));
        let entries = scopes
            .into_iter()
            .chain(fields)
            .flat_map(|(scope, namespace)| {
                namespace
                    .active
                    .iter()
                    .map(move |(name, &id)| (id, scope, Some(name.as_str())))
                    .chain(namespace.retired.iter().map(move |&id| (id, scope, None)))
            });
        let sites = self
            .derived_sites
            .active
            .iter()
            .map(|(name, &id)| Ok((id, self.site_id(name)?)))
            .collect::<Result<_, LockError>>()?;
        LockSnapshot::new(LineageId(lineage), entries, sites)
            .map_err(|_| LockError::Invalid("invalid lock reservations".into()))
    }

    pub(crate) fn normalize(&mut self) -> Result<BTreeSet<u32>, LockError> {
        require(self.version == 1, "unsupported lock version")?;
        require(
            self.lineage.len() == 64
                && self
                    .lineage
                    .bytes()
                    .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase()),
            "invalid lineage",
        )?;
        let roots = self
            .exports
            .active
            .keys()
            .filter_map(|key| key.strip_prefix("root-view:"))
            .collect::<Vec<_>>();
        require(
            roots.is_empty()
                || (roots.len() == 1
                    && roots[0].ends_with(".[UI]")
                    && self.views.active.contains_key(roots[0])),
            "invalid root view",
        )?;
        let mut reserved = BTreeSet::new();
        let namespaces = [
            &mut self.relations,
            &mut self.derived_sites,
            &mut self.handlers,
            &mut self.views,
            &mut self.templates,
            &mut self.exports,
            &mut self.policies,
        ];
        for scope in namespaces.into_iter().chain(self.fields.values_mut()) {
            require(!scope.active.contains_key(""), "empty declaration name")?;
            scope.retired.sort_unstable();
            for id in scope.active.values().chain(&scope.retired) {
                require(reserved.insert(*id), "duplicate permanent ID")?;
            }
        }
        let ids = self
            .relations
            .active
            .values()
            .chain(&self.relations.retired);
        require(
            self.fields.len() == self.relations.active.len() + self.relations.retired.len()
                && ids.into_iter().all(|id| self.fields.contains_key(id)),
            "invalid field scopes",
        )?;
        require(
            self.relations
                .retired
                .iter()
                .all(|id| self.fields[id].active.is_empty()),
            "active fields on retired relation",
        )?;
        Ok(reserved)
    }
}

/// The name of a declaration that belongs to a site or to a contract, after that
/// is renamed.
fn renamed(name: &str, from: &str, to: &str) -> Option<String> {
    let (kind, path) = ["response:", "provide:"]
        .into_iter()
        .find_map(|kind| Some((kind, name.strip_prefix(kind)?)))
        .unwrap_or(("", name));
    let part = path.strip_prefix(from)?;
    let separators: &[char] = if is_contract(from) {
        &['.']
    } else {
        &['/', ':']
    };
    (part.is_empty() || part.starts_with(separators)).then(|| format!("{kind}{to}{part}"))
}

/// Returns true for the name of a contract with other patterns, such as the type
/// of an `InstanceRef`, and for the name of what the contract declares. The
/// name has a hash of the contract's fields, so it changes with them and tells
/// an author nothing.
fn is_contract(name: &str) -> bool {
    let name = name.strip_prefix("provide:").unwrap_or(name);
    let hash = name.strip_prefix("interface:").unwrap_or_default();
    hash.bytes().take_while(u8::is_ascii_hexdigit).count() == 64
}

/// Returns true if a path gives a site a number for its order, such as
/// `entry#List/request/0` and the names of what that site declares.
pub(crate) fn is_numbered(name: &str) -> bool {
    let kinds = [
        "/request/",
        "/call:",
        "/slot:",
        "/searchText/",
        "/nearest/",
        "/integrity/",
        "/dynamic:",
        "/fetch/",
    ];
    kinds.iter().any(|kind| has_number(name, kind))
}

fn has_number(name: &str, kind: &str) -> bool {
    // The path of a module is before `#` and after what applies one of its
    // patterns.
    let path = name.split_once('#').map_or(name, |(_, path)| path);
    let applied = ["/apply:", "/instance:"].map(|kind| path.find(kind).unwrap_or(path.len()));
    let path = &path[..applied[0].min(applied[1])];
    path.match_indices(kind).any(|(start, _)| {
        let number = path[start + kind.len()..].split(['/', ':']).next();
        number.is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    })
}

/// Returns true for the entry of a slice that counts from the end of a list,
/// such as `entry#List/slice/0`. Only an earlier compiler made one, and a plan
/// of this compiler does not use it. It leaves the lock with the next change,
/// and the author has nothing to decide.
fn is_slice(section: &str, name: &str) -> bool {
    section == "derivedSites" && has_number(name, "/slice/")
}

impl PlanLock {
    fn sections(&mut self) -> [(&'static str, &mut Namespace); 7] {
        [
            ("relations", &mut self.relations),
            ("derivedSites", &mut self.derived_sites),
            ("handlers", &mut self.handlers),
            ("views", &mut self.views),
            ("templates", &mut self.templates),
            ("exports", &mut self.exports),
            ("policies", &mut self.policies),
        ]
    }

    /// Returns true if the lock numbers a site by its order (PLAN-12). Only the
    /// source that the lock was made from shows which site has which number.
    pub fn numbers_sites(&self) -> bool {
        let policies = self.policies.active.keys();
        let mut names = self.derived_sites.active.keys().chain(policies);
        names.any(|name| is_numbered(name))
    }

    /// Returns true if the lock has an entry for the site. Required integrity
    /// has only a policy.
    pub(crate) fn has_site(&self, path: &str) -> bool {
        let policies = &self.policies.active;
        self.derived_sites.active.contains_key(path)
            || policies.contains_key(&format!("{path}:requirement"))
    }

    /// Takes the names of `named` for the sites that this lock numbers by their
    /// order. A compile with `LockMode::NameSites` made `named` from `stored`.
    /// The locks have the same lineage, and an identifier means the same
    /// declaration in each. A site that the author names by its number in
    /// `edits` keeps that number for the decision.
    pub fn take_site_names(
        &mut self,
        stored: &PlanLock,
        named: &PlanLock,
        edits: &BTreeMap<String, Edits>,
    ) {
        let (mut stored, mut named) = (stored.clone(), named.clone());
        let decided: Vec<_> = edits
            .values()
            .flat_map(|e| e.renames.iter().map(|(from, _)| from).chain(&e.retire))
            .collect();
        let numbered = |name: &str| {
            is_numbered(name) && !decided.iter().any(|d| renamed(name, d, d).is_some())
        };
        let sources = stored.sections().into_iter().zip(named.sections());
        for ((_, scope), ((_, before), (_, names))) in self.sections().into_iter().zip(sources) {
            let active = scope.active.iter().filter(|(old, _)| numbered(old));
            let numbers: BTreeMap<u32, String> =
                active.map(|(old, id)| (*id, old.clone())).collect();
            let own = names.active.iter().filter_map(|(name, id)| {
                let old = numbers.get(id)?;
                (!scope.active.contains_key(name)).then(|| (old.clone(), name.clone(), *id))
            });
            let own: Vec<_> = own.collect();
            // Of two numbers for one site, the name has one. The author decides
            // about a site that an earlier save removed.
            let left = numbers
                .iter()
                .filter(|(id, _)| names.retired.contains(id) && !before.retired.contains(id));
            for (id, old) in left {
                scope.active.remove(old);
                scope.retire(*id);
            }
            for (old, name, id) in own {
                scope.active.remove(&old);
                scope.active.insert(name, id);
            }
        }
    }

    /// Gives sites other names. The identifiers of everything that a site
    /// declares stay the same. The call of a handler that two patterns run can
    /// have two numbers. Its name then takes the identifier of the last rename
    /// for it, and the other one is retired.
    pub(crate) fn rename_sites(&mut self, renames: &[(String, String)]) {
        for (_, scope) in self.sections() {
            for (from, to) in renames {
                let names: Vec<_> = scope
                    .active
                    .iter()
                    .filter_map(|(name, &id)| Some((name.clone(), renamed(name, from, to)?, id)))
                    .collect();
                for (name, new, id) in names {
                    scope.active.remove(&name);
                    if let Some(other) = scope.active.insert(new, id) {
                        scope.retire(other);
                    }
                }
            }
        }
    }
}

/// Adds what follows from the edits, so that the author decides once for each
/// site and each contract. Everything that one of them declares goes with it.
/// If the source changed only one contract, there is nothing to decide. The new
/// contract gets the identifier of the earlier one, which the stored references
/// have.
fn completed_edits(
    edits: &BTreeMap<String, Edits>,
    lock: &mut PlanLock,
    declarations: &Declarations,
) -> BTreeMap<String, Edits> {
    let mut all = edits.clone();
    all.entry("exports".into())
        .or_default()
        .renames
        .extend(changed_contract(edits.get("exports"), lock, declarations));
    let sites = lock.derived_sites.active.clone();
    let mut moved = Vec::new();
    for (section, edits) in &all {
        let renames = edits.renames.iter().map(|(from, to)| (from, Some(to)));
        let retired = edits.retire.iter().map(|name| (name, None));
        let moves = renames.chain(retired).filter(|(name, _)| match &**section {
            "relations" => sites.contains_key(*name),
            "exports" => is_contract(name),
            _ => false,
        });
        moved.extend(moves.map(|(from, to)| (from.clone(), to.cloned())));
    }
    for (from, to) in moved {
        for (section, scope) in lock.sections().into_iter().skip(1) {
            let declared = match section {
                "derivedSites" => &declarations.derived_sites,
                "handlers" => &declarations.handlers,
                "views" => &declarations.views,
                "templates" => &declarations.templates,
                "exports" => &declarations.exports,
                _ => &declarations.policies,
            };
            for name in scope.active.keys() {
                let decided = |e: &Edits| {
                    e.retire.contains(name) || e.renames.iter().any(|(old, _)| old == name)
                };
                let taken = |e: &Edits, new: &str| e.renames.iter().any(|(_, to)| to == new);
                let Some(new) = renamed(name, &from, to.as_ref().unwrap_or(&from)) else {
                    continue;
                };
                if declared.contains(name) || all.get(section).is_some_and(decided) {
                    continue;
                }
                let edits = all.entry(section.into()).or_default();
                let free = !scope.active.contains_key(&new) && !taken(edits, &new);
                if to.is_some() && declared.contains(&new) && free {
                    edits.renames.push((name.clone(), new));
                } else {
                    edits.retire.push(name.clone());
                }
            }
        }
    }
    all
}

/// The earlier and the new name of a contract, if the source changed only one
/// that `decided` says nothing about.
fn changed_contract(
    decided: Option<&Edits>,
    lock: &PlanLock,
    declarations: &Declarations,
) -> Option<(String, String)> {
    let (active, declared) = (&lock.exports.active, &declarations.exports);
    let open = |name: &&String| {
        is_contract(name)
            && !decided.is_some_and(|edits| {
                let mut renames = edits.renames.iter();
                edits.retire.contains(name) || renames.any(|(a, b)| a == *name || b == *name)
            })
    };
    let mut missing = active.keys().filter(open).filter(|n| !declared.contains(n));
    let mut added = declared
        .iter()
        .filter(open)
        .filter(|n| !active.contains_key(*n));
    let pair = (missing.next()?.clone(), added.next()?.clone());
    (missing.next().is_none() && added.next().is_none()).then_some(pair)
}

impl crate::CompileRequest {
    pub(crate) fn lineage(&self, analysis: &crate::Analysis) -> String {
        self.lock
            .as_ref()
            .map(|l| l.lineage.clone())
            .or_else(|| self.lock_mode.initial_lineage())
            .unwrap_or_else(|| default_lineage(analysis, &self.entry))
    }
}

impl LockMode {
    fn initial_lineage(self) -> Option<String> {
        match self {
            Self::InitWithLineage(bytes) => {
                Some(bytes.iter().map(|b| format!("{b:02x}")).collect())
            }
            _ => None,
        }
    }

    pub(crate) fn validate(self, lock: Option<&PlanLock>) -> Result<(), LockError> {
        match (self, lock) {
            (Self::Init | Self::InitWithLineage(_), None) => Ok(()),
            (Self::Init | Self::InitWithLineage(_), Some(_)) => {
                Err(LockError::Invalid("lock already exists".into()))
            }
            (_, None) => Err(LockError::Invalid("missing lock".into())),
            (_, Some(lock)) => lock.clone().normalize().map(|_| ()),
        }
    }

    /// Reconciles a complete declaration set atomically. Edits use namespace keys
    /// such as `relations` and `fields/42`. Initialization alone creates a lineage.
    pub fn reconcile(
        self,
        previous: Option<&PlanLock>,
        lineage: &str,
        declarations: &Declarations,
        edits: &BTreeMap<String, Edits>,
    ) -> Result<(PlanLock, Diff), LockError> {
        self.validate(previous)?;
        require(
            self.initial_lineage().is_none_or(|id| id == lineage),
            "lineage mismatch",
        )?;
        let mut lock = match previous {
            Some(lock) => lock.clone(),
            None => PlanLock::new(lineage.into())?,
        };
        require(lock.lineage == lineage, "lineage mismatch")?;
        let reserved = lock.normalize()?;
        let mut state = Reconcile {
            lineage,
            reserved,
            diff: Diff::default(),
            mode: self,
            edits: completed_edits(edits, &mut lock, declarations),
        };
        let relations: BTreeMap<_, _> = declarations
            .relations
            .iter()
            .map(|(n, f)| (n.clone(), f))
            .collect();
        require(
            relations.len() == declarations.relations.len(),
            "duplicate relation",
        )?;
        state.scope("relations", &mut lock.relations, relations.keys())?;
        let mut active: Vec<_> = lock.relations.active.iter().collect();
        active.sort_by_key(|(name, _)| name_order(name));
        for (name, id) in active {
            state.scope(
                &format!("fields/{id}"),
                lock.fields.entry(*id).or_default(),
                relations[name],
            )?;
        }
        for id in &lock.relations.retired {
            state.scope(
                &format!("fields/{id}"),
                lock.fields.entry(*id).or_default(),
                std::iter::empty(),
            )?;
        }
        for (key, scope, names) in [
            (
                "derivedSites",
                &mut lock.derived_sites,
                &declarations.derived_sites,
            ),
            ("handlers", &mut lock.handlers, &declarations.handlers),
            ("views", &mut lock.views, &declarations.views),
            ("templates", &mut lock.templates, &declarations.templates),
            ("exports", &mut lock.exports, &declarations.exports),
            ("policies", &mut lock.policies, &declarations.policies),
        ] {
            state.scope(key, scope, names)?;
        }
        require(state.edits.is_empty(), "unknown edit namespace")?;
        if self.keeps_numbers() && state.diff != Diff::default() {
            return Err(LockError::Changes(state.diff));
        }
        Ok((lock, state.diff))
    }
}

struct Reconcile<'a> {
    lineage: &'a str,
    reserved: BTreeSet<u32>,
    mode: LockMode,
    edits: BTreeMap<String, Edits>,
    diff: Diff,
}

impl Reconcile<'_> {
    fn scope<'a>(
        &mut self,
        key: &str,
        scope: &mut Namespace,
        names: impl IntoIterator<Item = &'a String>,
    ) -> Result<(), LockError> {
        let mut declared = BTreeSet::new();
        for name in names {
            require(!name.is_empty(), "empty declaration")?;
            if !declared.insert(name.clone()) {
                return Err(LockError::Invalid(format!(
                    "duplicate declaration {name} in {key}"
                )));
            }
        }
        // A field label records the spelling for describe. It cannot rename
        // an export or carry its ID across edits. Retire its own ID on change.
        let label = |name: &str| key == "exports" && interface_name(name);
        let mut edits = self.edits.remove(key).unwrap_or_default();
        edits.renames.sort();
        for (from, to) in edits.renames {
            require(
                !label(&from)
                    && !label(&to)
                    && !declared.contains(&from)
                    && declared.contains(&to)
                    && !scope.active.contains_key(&to),
                "invalid rename",
            )?;
            let id = scope
                .active
                .remove(&from)
                .ok_or_else(|| LockError::Invalid("unknown rename".into()))?;
            scope.active.insert(to.clone(), id);
            self.diff.renamed.push((key.into(), from, to, id));
        }
        let mut confirmed = BTreeSet::new();
        for name in edits.retire {
            require(
                scope.active.contains_key(&name)
                    && !declared.contains(&name)
                    && confirmed.insert(name),
                "invalid retirement",
            )?;
        }
        // The compiler makes the names of a contract, of its members and of what it
        // declares. A save writes their numbers anew wherever they are stored, so the
        // author decides nothing about them.
        let made = |name: &str| {
            !key.starts_with("fields/")
                && (is_contract(name) || key == "exports" && name.starts_with("member:"))
        };
        if !self.mode.keeps_numbers() {
            let asked = |n: &&String| !label(n) && !made(n);
            let kept = |n: &String| declared.contains(n) || confirmed.contains(n);
            let names = scope.active.keys().filter(asked);
            let missing: Vec<_> = names.filter(|n| !is_slice(key, n) && !kept(n)).collect();
            let names = declared.iter().filter(asked);
            let added: Vec<_> = names.filter(|n| !scope.active.contains_key(*n)).collect();
            if !missing.is_empty() && !added.is_empty() {
                return Err(LockError::Ambiguous {
                    section: key.into(),
                    missing: missing.into_iter().cloned().collect(),
                    added: added.into_iter().cloned().collect(),
                });
            }
        }
        for (name, id) in std::mem::take(&mut scope.active) {
            let kept = self.mode.keeps_numbers() && is_slice(key, &name);
            if declared.remove(&name) || kept {
                scope.active.insert(name, id);
            } else {
                scope.retired.push(id);
                self.diff.retired.push((key.into(), name, id));
            }
        }
        scope.retired.sort_unstable();
        for name in declared {
            let hash = Sha256::digest(serde_json::to_vec(&(self.lineage, key, &name))?);
            let mut id = u32::from_be_bytes(hash[..4].try_into().unwrap()).max(1);
            while !self.reserved.insert(id) {
                id = id.wrapping_add(1).max(1);
            }
            scope.active.insert(name.clone(), id);
            self.diff.added.push((key.into(), name, id));
        }
        Ok(())
    }
}
