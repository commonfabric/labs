//! The exact executable hashes and field IDs of the bundled row patterns.

use std::collections::BTreeMap;
use std::sync::LazyLock;

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, PlanLock, compile_in_process,
    lock::Edits as LockEdits,
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, VerbId, decode_executable};

use super::Surface;
use crate::auth::hex;

pub const PROPOSALS_SOURCE: &str =
    include_str!("../../../../../patterns/system/proposals/main.tsx");
pub const PROFILE_SOURCE: &str = include_str!("../../../../../patterns/system/profile/main.tsx");
pub const REQUESTS_SOURCE: &str =
    include_str!("../../../../../patterns/system/harness-requests/main.tsx");

pub struct Pattern {
    pub request: CompileRequest,
    pub compiled: CompiledPlan,
    pub plan: ExecutablePlan,
    lock_edits: BTreeMap<String, LockEdits>,
}

impl Pattern {
    fn compile(
        modules: &[(&str, &str)],
        lineage: Option<[u8; 32]>,
        lock_edits: BTreeMap<String, LockEdits>,
    ) -> Self {
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: modules
                .iter()
                .map(|&(path, source)| (path.into(), source.into()))
                .collect(),
            lock: None,
            edits: Default::default(),
            lock_mode: lineage.map_or(LockMode::Init, LockMode::InitWithLineage),
            limits: Default::default(),
        };
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&request)
        else {
            panic!("Invalid bundled pattern")
        };
        let plan = decode_executable(&compiled.plan_bytes).expect("bundled executable");
        Self {
            request,
            compiled: *compiled,
            plan,
            lock_edits,
        }
    }

    /// Selects only the declared lock edits whose targets remain active in `lock`.
    pub(super) fn edits_for(&self, lock: &PlanLock) -> BTreeMap<String, LockEdits> {
        let mut applicable = BTreeMap::new();
        for (section, edits) in &self.lock_edits {
            let active = match section.as_str() {
                "relations" => Some(&lock.relations.active),
                "derivedSites" => Some(&lock.derived_sites.active),
                "handlers" => Some(&lock.handlers.active),
                "views" => Some(&lock.views.active),
                "templates" => Some(&lock.templates.active),
                "exports" => Some(&lock.exports.active),
                "policies" => Some(&lock.policies.active),
                other => other
                    .strip_prefix("fields/")
                    .and_then(|id| id.parse::<u32>().ok())
                    .and_then(|id| lock.fields.get(&id).map(|ns| &ns.active)),
            };
            let Some(active) = active else {
                continue;
            };
            let renames: Vec<_> = edits
                .renames
                .iter()
                .filter(|(from, to)| active.contains_key(from) && !active.contains_key(to))
                .cloned()
                .collect();
            let retire: Vec<_> = edits
                .retire
                .iter()
                .filter(|name| active.contains_key(*name))
                .cloned()
                .collect();
            if !renames.is_empty() || !retire.is_empty() {
                applicable.insert(section.clone(), LockEdits { renames, retire });
            }
        }
        applicable
    }

    pub fn hash(&self) -> PlanHash {
        PlanHash(self.compiled.plan_hash)
    }

    pub fn verb(&self, name: &str) -> u32 {
        self.plan
            .interface
            .verbs
            .iter()
            .find(|(_, v)| v.name.current.index_key() == name.as_bytes())
            .expect("bundled verb")
            .0
            .0
    }
}

// Freeze the compiler's default lineages over the original sorted pattern
// names. Adding a card must not give the system root a different identity.
const HOME_LINEAGE: [u8; 32] = [
    0xb1, 0xf0, 0x6a, 0x47, 0x4e, 0xd6, 0x4b, 0x95, 0x62, 0x47, 0xe8, 0x10, 0xe0, 0xc8, 0x56, 0x37,
    0xf6, 0xeb, 0x01, 0xe8, 0x74, 0xea, 0xc3, 0x15, 0xf8, 0x23, 0xff, 0x19, 0xae, 0xd5, 0x81, 0x66,
];

pub static HOME_ROOT: LazyLock<Pattern> = LazyLock::new(|| {
    Pattern::compile(
        &[
            (
                "main.tsx",
                include_str!("../../../../../patterns/system/home/main.tsx"),
            ),
            (
                "cards.tsx",
                include_str!("../../../../../patterns/system/home/cards.tsx"),
            ),
            (
                "inbox.ts",
                include_str!("../../../../../patterns/system/home/inbox.ts"),
            ),
            (
                "model.ts",
                include_str!("../../../../../patterns/system/home/model.ts"),
            ),
        ],
        Some(HOME_LINEAGE),
        BTreeMap::new(),
    )
});
pub static PROPOSALS: LazyLock<Pattern> = LazyLock::new(|| {
    Pattern::compile(
        &[("main.tsx", PROPOSALS_SOURCE)],
        Some(content_hash(br#"["Proposals"]"#)),
        BTreeMap::new(),
    )
});
pub static PROFILE_ROOT: LazyLock<Pattern> = LazyLock::new(|| {
    Pattern::compile(
        &[("main.tsx", PROFILE_SOURCE)],
        Some(content_hash(br#"["Profile"]"#)),
        BTreeMap::new(),
    )
});
pub static REQUESTS: LazyLock<Pattern> =
    LazyLock::new(|| Pattern::compile(&[("main.tsx", REQUESTS_SOURCE)], None, BTreeMap::new()));

mod publication;
pub(crate) use publication::publish;

pub(crate) fn standalone(hash: PlanHash) -> bool {
    hash == PROPOSALS.hash() || hash == REQUESTS.hash()
}

/// The verbs of the Proposals pattern that need a person's gesture.
const DECISIONS: [&str; 3] = ["approve", "reject", "expire"];

/// The view that shows the person what a decision without a template is
/// about. Only decisions on the deployment's own proposals have one.
pub(super) fn decision_view(surface: &Surface) -> Option<u32> {
    if !DECISIONS
        .iter()
        .any(|name| surface.matches_export(PROPOSALS.hash(), VerbId(PROPOSALS.verb(name))))
    {
        return None;
    }
    let mut outputs = PROPOSALS.plan.interface.outputs.iter();
    outputs
        .find(|(_, output)| output.name.current.index_key() == b"proposals")
        .map(|(view, _)| view.0)
}

pub(super) fn decisions() -> [Surface; 3] {
    DECISIONS.map(|name| Surface {
        plan: hex(&PROPOSALS.hash().0),
        kind: super::SurfaceKind::Verb,
        verb: PROPOSALS.verb(name),
        template: hex(&PROPOSALS.hash().0),
        // The shell has no template to number the action, so it signs the verb.
        action: PROPOSALS.verb(name).to_string(),
        purpose: format!("{name} a Home proposal"),
        inputs: [(0, "proposalId".into()), (1, "settlement".into())].into(),
    })
}
