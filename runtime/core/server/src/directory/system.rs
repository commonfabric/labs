//! The exact executable hashes and field IDs of the bundled row patterns.

use std::collections::BTreeMap;
use std::sync::{LazyLock, OnceLock};

use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, LockMode, PlanLock, compile_in_process,
    lock::Edits as LockEdits,
};
use commonfabric_core_exec::space_instance::{PrincipalId, SpaceInstance};
use commonfabric_core_identity::releases::{
    Action, PublicationStatement, SignedStatement, Statement,
};
use commonfabric_core_ir::bundle::content_hash;
use commonfabric_core_ir::plan::{ExecutablePlan, PlanHash, decode_executable};

use super::Surface;
use crate::{
    HostResult,
    auth::{hex, log_error},
};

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
    pub(super) fn compile(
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

    /// Another version of a pattern, which some compiler made of `request`.
    #[cfg(feature = "measure")]
    #[doc(hidden)]
    pub fn version(request: CompileRequest, compiled: CompiledPlan) -> HostResult<Self> {
        Ok(Self {
            plan: decode_executable(&compiled.plan_bytes)?,
            request,
            compiled,
            lock_edits: BTreeMap::new(),
        })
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

    /// The name that the pattern's source declares.
    pub fn name(&self) -> &str {
        // The lock names the declaration `entry#Name`.
        let root = &self.compiled.root;
        root.rsplit('#').next().unwrap_or(root)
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
            (
                "saved-pieces.ts",
                include_str!("../../../../../patterns/system/home/saved-pieces.ts"),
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
#[cfg(feature = "measure")]
#[doc(hidden)]
pub use publication::{publish_at, published};

/// Whether an installation without a directory runs `plan` as an instance of
/// its own beside the root.
pub(crate) fn standalone(plan: PlanHash) -> bool {
    plan == PROPOSALS.hash() || plan == REQUESTS.hash()
}

/// One release of the deployment's own Proposals pattern (EFFECT-54).
pub(crate) struct Proposals {
    pub plan: PlanHash,
    /// The only verb that is not a decision of the owner. The server refuses
    /// every verb of a release without it, since it cannot tell which is which.
    /// A release that it cannot read has none.
    pub propose: Option<u32>,
    /// The argument of `propose` that names the signing delegate. The server
    /// refuses each proposal to a release without it.
    pub delegate: Option<u32>,
    /// The view that shows the person what a decision is about.
    pub view: Option<u32>,
    /// Every other verb. Each needs a person's gesture.
    pub decisions: Vec<Surface>,
}

impl Proposals {
    /// Reads the numbers of a release from its plan, and the names of the
    /// arguments from its lock.
    fn new(hash: PlanHash, plan: &ExecutablePlan, lock: &PlanLock) -> Self {
        let interface = &plan.interface;
        let arguments = lock.verb_fields();
        let mut verbs = interface.verbs.iter();
        let propose = verbs
            .find(|(_, verb)| verb.name.current.index_key() == b"propose")
            .map(|(id, _)| id.0);
        let mut views = interface.outputs.iter();
        let decisions = interface.verbs.iter();
        Self {
            plan: hash,
            propose,
            delegate: propose
                .and_then(|verb| arguments.get(&verb)?.iter().position(|n| n == "delegate"))
                .map(|id| id as u32),
            view: views
                .find(|(_, output)| output.name.current.index_key() == b"proposals")
                .map(|(view, _)| view.0),
            decisions: decisions
                .filter(|(id, _)| propose != Some(id.0))
                .map(|(id, verb)| Surface {
                    plan: hex(&hash.0),
                    kind: super::SurfaceKind::Verb,
                    verb: id.0,
                    template: hex(&hash.0),
                    // The shell has no template to number the action, so it
                    // signs the verb.
                    action: id.0.to_string(),
                    purpose: format!(
                        "{} a Home proposal",
                        String::from_utf8_lossy(verb.name.current.index_key())
                    ),
                    inputs: (0..)
                        .zip(arguments.get(&id.0).into_iter().flatten().cloned())
                        .collect(),
                })
                .collect(),
        }
    }

    /// What the server's rules need and this release does not have.
    fn missing(&self) -> Option<&'static str> {
        [
            (self.propose, "Missing verb propose"),
            (self.delegate, "Missing argument delegate"),
            (self.view, "Missing view proposals"),
        ]
        .into_iter()
        .find_map(|(part, message)| part.is_none().then_some(message))
    }

    /// Reads release `number` from the deployment's own space. A Home has its
    /// own copy of the plan and can run it where the deployment has lost a part
    /// of the release, so the server still recognizes it and refuses every
    /// verb. A plan that does not decode does not come here, because its space
    /// does not open.
    fn read(core: &SpaceInstance, hash: PlanHash, number: u64) -> Self {
        let read = || -> HostResult<_> {
            let plan = core.executable_bytes(hash)?.ok_or("Missing plan")?;
            let lock = core.store().source_lock(hash)?.ok_or("Missing lock")?;
            let lock = PlanLock::parse(std::str::from_utf8(&lock)?);
            let lock = lock.map_err(|e| format!("{e:?}"))?;
            Ok(Self::new(hash, &decode_executable(&plan)?, &lock))
        };
        let refused = |what| format!("Proposals release {number} refuses {what}");
        match read() {
            Ok(release) => {
                if let Some(message) = release.missing() {
                    log_error(&refused("some verbs"), message);
                }
                release
            }
            Err(error) => {
                log_error(&refused("every verb"), error);
                Self {
                    plan: hash,
                    propose: None,
                    delegate: None,
                    view: None,
                    decisions: vec![],
                }
            }
        }
    }
}

/// The release that this server compiles.
static CURRENT: LazyLock<Proposals> = LazyLock::new(|| {
    let lock = &PROPOSALS.compiled.updated_lock;
    Proposals::new(PROPOSALS.hash(), &PROPOSALS.plan, lock)
});

/// Whether the server has a rule of its own for the verb that `surface` names.
pub(super) fn decides(surface: &Surface) -> bool {
    let mut decisions = CURRENT.decisions.iter();
    decisions.any(|d| (&d.plan, d.kind, d.verb) == (&surface.plan, surface.kind, surface.verb))
}

/// The plans whose verbs the server binds to rules of its own. A Home can
/// run an earlier release of the Proposals pattern than the one in this
/// server, and the same rules apply to it.
#[derive(Default)]
pub struct Supplied {
    earlier: OnceLock<Vec<Proposals>>,
    refused: OnceLock<BTreeMap<String, String>>,
}

impl Supplied {
    /// The release that `plan` is, if this deployment supplies it.
    pub(crate) fn proposals(&self, plan: PlanHash) -> Option<&Proposals> {
        if plan == CURRENT.plan {
            return Some(&CURRENT);
        }
        self.earlier.get()?.iter().find(|r| r.plan == plan)
    }

    /// The system patterns that this server could not update at its start, each
    /// with the rule that refused the update. Their installed versions stay in
    /// use.
    pub(crate) fn refused(&self) -> Option<&BTreeMap<String, String>> {
        self.refused.get().filter(|refused| !refused.is_empty())
    }

    pub(crate) fn contains(&self, plan: PlanHash) -> bool {
        plan == REQUESTS.hash() || self.proposals(plan).is_some()
    }

    /// Adds every release of the pattern that this deployment published. Only
    /// a release whose statement cannot be read stays unknown.
    fn load(&self, core: &SpaceInstance, publisher: PrincipalId) -> HostResult<()> {
        if let Some(message) = CURRENT.missing() {
            return Err(format!("Invalid proposals pattern: {message}").into());
        }
        let mut releases = BTreeMap::new();
        let recorded = core
            .releases(publisher, PROPOSALS.plan.header.lineage)
            .map_err(|e| format!("Missing proposals releases: {e:?}"))?;
        for (index, record) in (1..).zip(recorded) {
            let signed = match SignedStatement::decode_stored(&record.bytes) {
                Ok(signed) => signed,
                Err(error) => {
                    let context = format!("Proposals release statement {index} is not readable");
                    log_error(&context, error);
                    continue;
                }
            };
            if let Statement::Publication(PublicationStatement {
                number,
                action: Action::Release { plan, .. },
                ..
            }) = signed.statement
            {
                releases.insert(plan, Proposals::read(core, PlanHash(plan), number));
            }
        }
        self.earlier
            .get_or_init(|| releases.into_values().collect());
        Ok(())
    }
}

/// EFFECT-54. A deployment can configure another verb of the same plan as
/// reviewed. Its gesture still signs a nonce from the server.
#[test]
fn only_a_decision_on_a_proposal_names_the_view_that_shows_it() {
    let earlier = publication::edited(&[("    expire: expire(", "    withdraw: expire(")]);
    let releases = [&*PROPOSALS, &earlier];
    assert_ne!(releases[0].hash(), releases[1].hash());
    let propose = releases.map(|pattern| Surface {
        plan: hex(&pattern.hash().0),
        kind: super::SurfaceKind::Verb,
        verb: pattern.verb("propose"),
        template: hex(&[2; 32]),
        action: "Propose".into(),
        purpose: "propose".into(),
        inputs: BTreeMap::new(),
    });
    let lock = &earlier.compiled.updated_lock;
    let release = Proposals::new(earlier.hash(), &earlier.plan, lock);
    let policy = super::CreationPolicy {
        reviewed_actions: propose.into(),
        supplied: Supplied {
            earlier: vec![release].into(),
            ..Default::default()
        }
        .into(),
        ..Default::default()
    };
    for (pattern, last) in releases.into_iter().zip(["expire", "withdraw"]) {
        let view = |name| {
            let surface = policy.surface(pattern.hash(), pattern.verb(name), None);
            surface.unwrap().1
        };
        assert_eq!(view("propose"), None);
        for name in ["approve", "reject", last] {
            assert!(view(name).is_some(), "{name}");
        }
    }
}

/// EFFECT-54. The rules need these names in the pattern's interface.
#[test]
fn a_release_without_a_part_of_the_interface_says_what_is_missing() {
    assert_eq!(CURRENT.missing(), None);
    for (from, to, message) in [
        ("    propose: propose(state),\n", "", "Missing verb propose"),
        ("delegate", "agent", "Missing argument delegate"),
        (
            "    proposals: proposals.map(",
            "    listed: proposals.map(",
            "Missing view proposals",
        ),
    ] {
        let pattern = publication::edited(&[(from, to)]);
        let lock = &pattern.compiled.updated_lock;
        let release = Proposals::new(pattern.hash(), &pattern.plan, lock);
        assert_eq!(release.missing(), Some(message));
    }
}
