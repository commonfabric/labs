//! The exact executable hashes and field IDs of the bundled row patterns.

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, compile_in_process,
};
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, decode_executable};
use std::sync::LazyLock;

use super::Surface;
use crate::auth::hex;

pub const PROPOSALS_SOURCE: &str =
    include_str!("../../../../../patterns-row/system/proposals/main.tsx");
pub const REQUESTS_SOURCE: &str =
    include_str!("../../../../../patterns-row/system/harness-requests/main.tsx");

pub struct Pattern {
    pub compiled: CompiledPlan,
    pub plan: ExecutablePlan,
}

impl Pattern {
    fn compile(source: &str) -> Self {
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        })
        else {
            panic!("Invalid bundled pattern")
        };
        let plan = decode_executable(&compiled.plan_bytes).expect("bundled executable");
        Self {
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

pub static PROPOSALS: LazyLock<Pattern> = LazyLock::new(|| Pattern::compile(PROPOSALS_SOURCE));
pub static REQUESTS: LazyLock<Pattern> = LazyLock::new(|| Pattern::compile(REQUESTS_SOURCE));

pub(crate) fn standalone(hash: PlanHash) -> bool {
    hash == PROPOSALS.hash() || hash == REQUESTS.hash()
}

pub(super) fn decisions() -> [Surface; 3] {
    ["approve", "reject", "expire"].map(|name| Surface {
        plan: hex(&PROPOSALS.hash().0),
        verb: PROPOSALS.verb(name),
        template: hex(&PROPOSALS.hash().0),
        action: format!("{name} proposal"),
        purpose: "Decide a Home proposal".into(),
        inputs: [(0, "proposalId".into()), (1, "settlement".into())].into(),
    })
}
