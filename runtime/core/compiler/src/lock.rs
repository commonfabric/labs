//! Permanent declaration IDs and the version 1 JSON lock contract.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt;

use commonfabric_core_ir::plan::{LineageId, RelationId, SiteId, UiTarget};
use commonfabric_core_verify::upgrade::{LockScope, LockSnapshot};
use serde::{Deserialize, Deserializer, Serialize, Serializer, de};
use sha2::{Digest, Sha256};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum LockMode {
    Check,

    /// Deterministic lineage for reproducible fixture builds.
    Init,

    Update,

    /// Caller-supplied fresh identity for an independent initial save (LIFE-57).
    InitWithLineage([u8; 32]),
}

/// Active names and permanent reservations within one scope.
#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Namespace {
    #[serde(deserialize_with = "unique", serialize_with = "ordered")]
    pub active: BTreeMap<String, u32>,
    pub retired: Vec<u32>,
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
        let mut state = Reconcile {
            lineage,
            reserved: lock.normalize()?,
            diff: Diff::default(),
            mode: self,
            edits: edits.clone(),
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
        if self == Self::Check && state.diff != Diff::default() {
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
        if self.mode != LockMode::Check {
            let missing: Vec<_> = scope
                .active
                .keys()
                .filter(|n| !label(n) && !declared.contains(*n) && !confirmed.contains(*n))
                .cloned()
                .collect();
            if !missing.is_empty() {
                let added: Vec<_> = declared
                    .iter()
                    .filter(|n| !label(n) && !scope.active.contains_key(*n))
                    .cloned()
                    .collect();
                if !added.is_empty() {
                    return Err(LockError::Ambiguous {
                        section: key.into(),
                        missing,
                        added,
                    });
                }
            }
        }
        for (name, id) in std::mem::take(&mut scope.active) {
            if declared.remove(&name) {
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
