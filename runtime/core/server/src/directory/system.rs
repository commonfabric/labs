//! The exact executable hashes and field IDs of the bundled row patterns.

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, compile_in_process,
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, decode_executable};
use std::sync::LazyLock;

use super::Surface;
use crate::auth::hex;

pub const PROPOSALS_SOURCE: &str =
    include_str!("../../../../../patterns/system/proposals/main.tsx");
pub const REQUESTS_SOURCE: &str =
    include_str!("../../../../../patterns/system/harness-requests/main.tsx");

pub struct Pattern {
    pub request: CompileRequest,
    pub compiled: CompiledPlan,
    pub plan: ExecutablePlan,
}

impl Pattern {
    fn compile(modules: &[(&str, &str)], lineage: Option<[u8; 32]>) -> Self {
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
        }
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
    )
});
pub static PROPOSALS: LazyLock<Pattern> = LazyLock::new(|| {
    Pattern::compile(
        &[("main.tsx", PROPOSALS_SOURCE)],
        Some(content_hash(br#"["Proposals"]"#)),
    )
});
pub static REQUESTS: LazyLock<Pattern> =
    LazyLock::new(|| Pattern::compile(&[("main.tsx", REQUESTS_SOURCE)], None));

mod publication;
pub(crate) use publication::publish;

pub(crate) fn standalone(hash: PlanHash) -> bool {
    hash == PROPOSALS.hash() || hash == REQUESTS.hash()
}

pub(super) fn decisions() -> [Surface; 3] {
    ["approve", "reject", "expire"].map(|name| Surface {
        plan: hex(&PROPOSALS.hash().0),
        kind: super::SurfaceKind::Verb,
        verb: PROPOSALS.verb(name),
        template: hex(&PROPOSALS.hash().0),
        action: format!("{name} proposal"),
        purpose: "Decide a Home proposal".into(),
        inputs: [(0, "proposalId".into()), (1, "settlement".into())].into(),
    })
}
