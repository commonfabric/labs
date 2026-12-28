//! LIFE-63..72. Save rechecks authority and retry state after compilation
//! before conditionally installing the result under the space writer.

use super::{Peer, create::Live};
use crate::auth::{decode_hex, hex};
use crate::{
    HostResult,
    compile::{CompileError, CompilePool},
    lifecycle::now,
    protocol::{Disposition, ReasonClass, Shown, call},
    source::{
        NativeEmitter, PlanEmitter,
        wire::{Fetched, fetched},
    },
};
use std::collections::BTreeMap;

use commonfabric_core_abi::{
    administration::{Condition, Options, Report},
    source::{self as wire, SaveResult, SourceMessage},
};
use commonfabric_core_compiler::{
    CompileRequest, CompileResponse, CompiledPlan, Diagnostic, LockMode, PlanLock, Severity,
    is_older,
};
use commonfabric_core_exec::space_instance::{
    self as core, AdminError, CompiledSave, CreatedRefusal, CreatedSources, Declined, HeldBack,
    Recompiled, SaveCondition, SaveRefusal, SaveRequest, Saved,
};
use commonfabric_core_ir::{
    bundle::content_hash,
    identity::Id,
    plan::{ExecutablePlan, LineageId, PlanHash, decode_plan, executable_hash},
};
use commonfabric_core_store::{
    binding::{self, SourceFiles, SourcePlan},
    events::PrincipalId,
    history,
};
use commonfabric_core_verify::{
    InstalledPlan, VerifiedPlan,
    upgrade::{
        LabelDifference, LockSnapshot, Target, UpgradePlan, UpgradeRejection, compare::Difference,
        label_difference,
    },
    verify_plan, with_plan_imports,
};

/// What an author can do about instances that cannot take a new version.
fn way_out(reason: CreatedRefusal) -> String {
    use commonfabric_core_verify::upgrade::{Target, UpgradeRejection as Reason};

    let instead = match reason {
        CreatedRefusal::KeptList(_) => return "Undo the change of that list".into(),
        CreatedRefusal::RetiredList(_) => {
            return "They keep their rows and go on working. The new list begins without any"
                .into();
        }
        CreatedRefusal::MigrationRequired(Some(Target::Field(..)))
        | CreatedRefusal::Upgrade(Reason::IncompatibleTypeWithoutMigration(Target::Field(..))) => {
            "Keep that field as it was and add one with another name"
        }
        CreatedRefusal::Upgrade(Reason::MissingDefault(_) | Reason::MissingInput(_)) => {
            "Give it a default"
        }
        _ => "Undo that change",
    };
    format!(
        "{instead}, or give the pattern another name. With another name, its existing instances \
         keep their version and their data, and the new pattern begins without any"
    )
}

fn created_name(store: &binding::Store, plan: PlanHash) -> HostResult<String> {
    let path = store.declaration_path(plan)?;
    let name = path.and_then(|path| Some(format!("`{}`", path.rsplit('#').next()?)));
    Ok(name.unwrap_or_else(|| "A pattern of this source".into()))
}

fn created_rule(reason: CreatedRefusal) -> &'static str {
    match reason {
        CreatedRefusal::MigrationRequired(_) => "migration-required",
        _ => "upgrade",
    }
}

/// Says what keeps the instances of a created pattern from its new version, in
/// the names of the new source.
fn created_cause(reason: CreatedRefusal, lock: &PlanLock) -> String {
    use commonfabric_core_verify::upgrade::{Target, UpgradeRejection as Reason};

    let find = |names: &BTreeMap<String, u32>, id: u32| {
        let name = names.iter().find(|(_, known)| **known == id)?.0;
        Some(name.clone())
    };
    // A list is `entry#Note.lines`. The fields that a pattern declares on
    // their own share `entry#Note/PerSpace`.
    let list = |id: u32| {
        let path = find(&lock.relations.active, id)?;
        let pattern = path.rsplit('#').next()?;
        Some(pattern.split_once('.').map(|(_, list)| list.to_string()))
    };
    let name = |target: Target| {
        let name = match target {
            Target::Relation(relation) | Target::Existence(relation) => list(relation.0)?,
            Target::Field(relation, field) => {
                let field = find(&lock.fields.get(&relation.0)?.active, field.0)?;
                Some(match list(relation.0)? {
                    Some(list) => format!("{list}.{field}"),
                    None => field,
                })
            }
            Target::Index(..) => None,
        };
        name.map(|name| format!("`{name}`"))
    };
    let named = |target| name(target).unwrap_or_else(|| "one of its fields".into());
    let named_list = |relation| {
        name(Target::Relation(relation)).map_or("a list".into(), |name| format!("the list {name}"))
    };
    match reason {
        CreatedRefusal::MigrationRequired(target) => format!(
            "{} needs a migration of their rows, which does not reach a pattern that another one \
             creates",
            target.map_or("the change".into(), |target| {
                format!("the change of {}", named(target))
            })
        ),
        CreatedRefusal::KeptList(relation) => format!(
            "they use {}, which this version changes in a way that theirs cannot read or write",
            named_list(relation)
        ),
        CreatedRefusal::RetiredList(relation) => format!(
            "{} is a new one in this version, and their rows are in the old one",
            named_list(relation)
        ),
        CreatedRefusal::Connected => "they depend on other instances that cannot take it".into(),
        CreatedRefusal::Upgrade(reason) => match reason {
            Reason::IncompatibleTypeWithoutMigration(target) => {
                format!("the type of {} changed", named(target))
            }
            Reason::MissingDefault(target) => {
                format!("{} is new and has no default", named(target))
            }
            Reason::MissingInput(input) => {
                let input = find(&lock.exports.active, input.0)
                    .and_then(|path| Some(path.rsplit_once('.')?.1.to_string()))
                    .map_or("one of its inputs".into(), |name| format!("`{name}`"));
                format!("{input} is new and has no default")
            }
            Reason::LoosenedConfidentiality(target) => {
                format!("the new policy of {} admits more readers", named(target))
            }
            Reason::LoosenedIntegrity(target) => {
                format!("the new policy of {} asks for less evidence", named(target))
            }
            Reason::ConsumerContractBroken(_) => {
                "it no longer fits another instance that is connected to them".into()
            }
            _ => "the server cannot compare it with theirs".into(),
        },
    }
}

// PLAN-104 reports the verified bindings, including those of linked plans.
fn guest_inventory(plans: &[SourcePlan<'_>]) -> Vec<String> {
    use commonfabric_core_ir::plan::{TemplateNode, Text, ValueShape};

    fn text(t: &Text) -> String {
        String::from_utf16_lossy(&t.to_utf16())
    }
    fn shape(s: &ValueShape) -> String {
        let mut ty = text(&s.kind);
        if !s.fields.is_empty() {
            let fields = s
                .fields
                .iter()
                .map(|field| {
                    let name = text(&field.name);
                    if name.is_empty() {
                        shape(field)
                    } else if field.kind.index_key().is_empty() {
                        name
                    } else {
                        format!("{name}: {}", shape(field))
                    }
                })
                .collect::<Vec<_>>();
            ty.push_str(&format!("({})", fields.join(", ")));
        }
        ty
    }

    let mut out = vec![];
    for source in plans {
        for (id, template) in &source.plan.templates {
            let mut nodes = vec![&template.root];
            while let Some(node) = nodes.pop() {
                match node {
                    TemplateNode::Element { children, .. }
                    | TemplateNode::Component { children, .. }
                    | TemplateNode::Fragment { children } => nodes.extend(children.iter().rev()),
                    TemplateNode::Guest { frame, .. } => {
                        let bindings = frame
                            .bindings
                            .iter()
                            .map(|b| {
                                format!("{} {} ({})", text(&b.kind), text(&b.name), shape(&b.shape))
                            })
                            .collect::<Vec<_>>();
                        let grants = frame.grants.iter().map(text).collect::<Vec<_>>();
                        out.push(format!(
                            "{}#{} template {} [{} + {}] bindings [{}] grants [{}]",
                            source.entry,
                            source.export,
                            id.0,
                            text(&frame.document.specifier),
                            text(&frame.script.specifier),
                            bindings.join(", "),
                            grants.join(", ")
                        ));
                    }
                    _ => {}
                }
            }
        }
    }
    out
}

struct Reply<'a> {
    entry: &'a str,
    id: u32,
    options: Options,
    generation: u64,
}

impl Live {
    pub(super) fn branch_install(
        &self,
        peer: &Peer,
        id: u64,
        key: &[u8],
    ) -> HostResult<Option<core::Installation>> {
        if !self.can_read_branch_receipt(peer, id) {
            return Ok(None);
        }
        self.core
            .branch_installation(peer.session.principal, id, key)
            .map_err(|_| "Cannot read branch installation".into())
    }

    pub(super) fn installation_reply(
        &self,
        event: [u8; 32],
        saved: Saved,
        lock: Vec<u8>,
        imports: Vec<[u8; 32]>,
    ) -> HostResult<Vec<u8>> {
        Reply {
            entry: "",
            id: 1,
            generation: self.generation,
            options: Options {
                client_event_id: Some(event.to_vec()),
                ..Default::default()
            },
        }
        .accepted(saved, lock, imports, vec![])
        .ok_or_else(|| "Invalid installation receipt".into())
    }
}

impl Reply<'_> {
    fn encode(&mut self, result: SaveResult, outcome: Option<call::Outcome>) -> Option<Vec<u8>> {
        let mut frame = SourceMessage::SavePatternResult {
            seq: 1,
            request_id: self.id,
            result,
            outcome: outcome.map(Box::new),
        };
        // The socket can still append a tag, a length and a session number.
        let encode = |frame: &SourceMessage, options: &Options| {
            frame
                .encode_with(options)
                .filter(|b| b.len() + 9 <= commonfabric_core_protocol::MAX_FRAME_BYTES)
        };
        if let Some(bytes) = encode(&frame, &self.options) {
            return Some(bytes);
        }
        for summarize in [true, false] {
            let notices = match &mut frame {
                SourceMessage::SavePatternResult {
                    result: SaveResult::Accepted { diagnostics, .. },
                    ..
                } => diagnostics,
                _ => &mut self.options.check_notices,
            };
            if notices.is_empty() {
                break;
            }
            notices.clear();
            if summarize {
                notices.push(wire::Diagnostic {
                    file: self.entry.into(),
                    line: 1,
                    column: 1,
                    rule: "D16".into(),
                    severity: wire::Severity::Notice,
                    message: "Compiler notices exceed the reply limits".into(),
                });
            }
            if let Some(bytes) = encode(&frame, &self.options) {
                return Some(bytes);
            }
        }
        // A committed receipt takes priority over an optional change report
        // and the echoed IDs. Keep the revision and the complete install.
        if let SourceMessage::SavePatternResult {
            result: SaveResult::Accepted { .. },
            ..
        } = frame
        {
            if self.options.report.take().is_some()
                && let Some(bytes) = encode(&frame, &self.options)
            {
                return Some(bytes);
            }
            if self.options.client_event_id.is_some() || self.options.bundle_id.is_some() {
                let minimal = Options {
                    revision: self.options.revision,
                    ..Default::default()
                };
                return encode(&frame, &minimal);
            }
        }
        None
    }

    fn failure(&mut self, class: ReasonClass, result: SaveResult) -> Option<Vec<u8>> {
        self.options
            .report
            .get_or_insert_with(Default::default)
            .refusal = Some(class.name().into());
        self.encode(result, None).or_else(|| {
            // A report or diagnostic list can exceed the reply frame.
            self.options.report.as_mut()?.changes.clear();
            self.encode(
                SaveResult::Rejected {
                    diagnostics: vec![wire::Diagnostic {
                        file: self.entry.into(),
                        line: 1,
                        column: 1,
                        rule: "D16".into(),
                        severity: wire::Severity::Error,
                        message: "The diagnostic report exceeds the reply limits".into(),
                    }],
                },
                None,
            )
        })
    }

    fn diagnostic(&mut self, rule: &str, message: impl Into<String>) -> Option<Vec<u8>> {
        self.classified(ReasonClass::Invalid, rule, message)
    }

    fn classified(
        &mut self,
        class: ReasonClass,
        rule: &str,
        message: impl Into<String>,
    ) -> Option<Vec<u8>> {
        let error = wire::Diagnostic {
            file: self.entry.into(),
            line: 1,
            column: 1,
            rule: rule.into(),
            message: message.into(),
            severity: wire::Severity::Error,
        };
        self.failure(
            class,
            SaveResult::Rejected {
                diagnostics: vec![error],
            },
        )
    }

    /// Reports a refusal. When a pattern that the entry creates is the cause,
    /// the message names that pattern, because the save was for the entry. For a
    /// loosened label, `unjudged` says why no plan but the installed one judged
    /// it.
    fn save_refusal(
        &mut self,
        store: &binding::Store,
        reason: SaveRefusal,
        lock: &PlanLock,
        unjudged: Option<&'static str>,
    ) -> HostResult<Option<Vec<u8>>> {
        let loosened = matches!(
            reason,
            SaveRefusal::Upgrade(error)
                | SaveRefusal::Created { reason: CreatedRefusal::Upgrade(error), .. }
            if matches!(
                error,
                UpgradeRejection::LoosenedConfidentiality(_) | UpgradeRejection::LoosenedIntegrity(_)
            )
        );
        let basis = unjudged.filter(|_| loosened).map(|why| {
            format!(
                " The label was compared with the installed plan, because {why}. The compiler \
                 and not the source may have loosened it."
            )
        });
        let SaveRefusal::Created { plan, reason } = reason else {
            return Ok(match (reason, basis) {
                (SaveRefusal::Upgrade(error), Some(basis)) => {
                    self.diagnostic("upgrade", format!("{error:?}.{basis}"))
                }
                _ => self.refusal(reason),
            });
        };
        let pattern = created_name(store, plan)?;
        let cause = created_cause(reason, lock);
        let problem = match reason {
            CreatedRefusal::KeptList(_) => "stay on an earlier version",
            _ => "cannot take this version",
        };
        let message = format!(
            "{pattern} has instances in this space that {problem}: {cause}. {}.{}",
            way_out(reason),
            basis.unwrap_or_default()
        );
        Ok(self.diagnostic(created_rule(reason), message))
    }

    /// Tells the author what a save could not do for a created pattern.
    fn held_back(
        &self,
        store: &binding::Store,
        held: HeldBack,
        lock: &PlanLock,
    ) -> HostResult<wire::Diagnostic> {
        let pattern = created_name(store, held.plan)?;
        let creation = if held.stops_creation {
            " No other instance of it can be created."
        } else {
            ""
        };
        Ok(wire::Diagnostic {
            file: self.entry.into(),
            line: 1,
            column: 1,
            rule: created_rule(held.reason).into(),
            severity: wire::Severity::Notice,
            message: format!(
                "{pattern} has instances in this space that stay on an earlier version: \
                 {}.{creation} These instances keep the label rules of that version, \
                 even if this save sets stricter ones. {}.",
                created_cause(held.reason, lock),
                way_out(held.reason)
            ),
        })
    }

    fn refusal(&mut self, reason: SaveRefusal) -> Option<Vec<u8>> {
        if let SaveRefusal::Condition { present_revision } = reason {
            self.options.revision = present_revision;
        }
        match diagnosis(reason) {
            Some((rule, message)) => self.classified(reason.class(), rule, message),
            None => self.failure(reason.class(), SaveResult::Refused),
        }
    }

    fn accepted(
        &mut self,
        saved: Saved,
        lock: Vec<u8>,
        sub_plan_hashes: Vec<[u8; 32]>,
        diagnostics: Vec<wire::Diagnostic>,
    ) -> Option<Vec<u8>> {
        self.options.revision = Some(saved.revision);
        self.options.bundle_id = saved.bundle_id;
        let outcome = call::Outcome {
            not_kept: vec![],
            observation: None,
            event: None,
            request: Some(self.id),
            generation: self.generation,
            disposition: Disposition::Committed {
                positions: call::Positions {
                    space: saved.position,
                    user: None,
                },
                result: Shown::Value(call::Value::Bytes(saved.plan_hash.0.to_vec())),
                minted: vec![],
            },
        };
        self.encode(
            SaveResult::Accepted {
                plan_hash: saved.plan_hash.0,
                lock,
                sub_plan_hashes,
                diagnostics,
            },
            Some(outcome),
        )
    }
}

#[cfg(test)]
fn receipt_reply() -> (Reply<'static>, Saved) {
    let reply = Reply {
        entry: "main.tsx",
        id: 9,
        generation: 1,
        options: Options::default(),
    };
    let saved = Saved {
        actor: core::PrincipalId([6; 32]),
        lineage: LineageId([1; 32]),
        plan_hash: PlanHash([2; 32]),
        revision: 3,
        bundle_id: Some([4; 32]),
        position: 5,
    };
    (reply, saved)
}

#[test]
fn oversized_notices_cannot_hide_a_committed_receipt() {
    let (mut reply, saved) = receipt_reply();
    let notice = wire::Diagnostic {
        file: "main.tsx".into(),
        line: 1,
        column: 1,
        rule: "D18".into(),
        severity: wire::Severity::Notice,
        message: "x".repeat(commonfabric_core_protocol::MAX_STRING_UNITS + 1),
    };
    let (mut check, _) = receipt_reply();
    check.options.check = true;
    check.options.report = Some(Report {
        plan_hash: Some(saved.plan_hash.0),
        ..Default::default()
    });
    check.options.check_notices = vec![notice.clone()];
    let preview = check.encode(SaveResult::Refused, None).unwrap();
    let (_, options) = SourceMessage::decode_with(&preview).unwrap();
    assert!(options.checked());
    assert_eq!(options.check_notices[0].rule, "D16");
    assert_eq!(options.check_notices[0].severity, wire::Severity::Notice);

    let bytes = reply
        .accepted(saved, vec![1], vec![], vec![notice])
        .unwrap();
    let (
        SourceMessage::SavePatternResult {
            result:
                SaveResult::Accepted {
                    plan_hash,
                    diagnostics,
                    ..
                },
            outcome: Some(outcome),
            ..
        },
        options,
    ) = SourceMessage::decode_with(&bytes).unwrap()
    else {
        panic!("expected an installation receipt");
    };
    assert_eq!(plan_hash, saved.plan_hash.0);
    assert_eq!(options.revision, Some(saved.revision));
    assert_eq!(outcome.request, Some(9));
    assert_eq!(diagnostics[0].rule, "D16");
    assert_eq!(diagnostics[0].severity, wire::Severity::Notice);
}

#[test]
fn a_near_limit_receipt_always_leaves_room_for_the_session() {
    use commonfabric_core_protocol::{MAX_FRAME_BYTES, session::Routing};

    let route = Routing {
        session: 7,
        ..Default::default()
    };
    for with_notice in [false, true] {
        let (mut reply, saved) = receipt_reply();
        reply.options.client_event_id = Some(vec![7; 32]);
        if !with_notice {
            reply.options.report = Some(Report {
                plan_hash: Some(saved.plan_hash.0),
                changes: vec!["Field added".into()],
                refusal: None,
            });
        }
        let overhead = reply.accepted(saved, vec![], vec![], vec![]).unwrap().len();
        // The receipt without notices fits the unaddressed frame by eight
        // bytes. Attaching a session requires nine.
        let lock_len = MAX_FRAME_BYTES - overhead - 8;
        let notices = if with_notice {
            vec![wire::Diagnostic {
                file: "main.tsx".into(),
                line: 1,
                column: 1,
                rule: "D18".into(),
                severity: wire::Severity::Notice,
                message: "Some paths are refused".into(),
            }]
        } else {
            vec![]
        };
        let bytes = reply
            .accepted(saved, vec![1; lock_len], vec![], notices)
            .unwrap();
        let bytes = route.attach(bytes).unwrap();
        let (
            SourceMessage::SavePatternResult {
                result:
                    SaveResult::Accepted {
                        plan_hash, lock, ..
                    },
                outcome: Some(outcome),
                ..
            },
            options,
        ) = SourceMessage::decode_with(&bytes).unwrap()
        else {
            panic!("expected an installation receipt");
        };
        assert_eq!(plan_hash, saved.plan_hash.0);
        assert_eq!(lock.len(), lock_len);
        assert_eq!(options.revision, Some(saved.revision));
        assert_eq!(outcome.request, Some(9));
        assert!(options.report.is_none());
        assert_eq!(options.client_event_id, (!with_notice).then(|| vec![7; 32]));
        assert_eq!(
            options.bundle_id,
            if with_notice { None } else { saved.bundle_id }
        );
    }
}

pub(crate) type Compilation = Result<(CompileRequest, CompileResponse), CompileError>;
type Submitted = Result<tokio::sync::oneshot::Receiver<Compilation>, CompileError>;

#[derive(Default)]
pub(crate) struct Compilations {
    pub save: Option<Compilation>,
    pub branch_len: Option<usize>,

    /// A new owner statement can make a compile that we skipped, or that
    /// could fail, necessary for the verdict (LIFE-96).
    without_basis: std::collections::BTreeSet<LineageId>,
    pub(super) replays: std::collections::BTreeMap<[u8; 32], Compilation>,

    /// Sources of installed versions, compiled again, by bundle hash, or why
    /// there is no such compile.
    recompiled:
        std::collections::BTreeMap<[u8; 32], Result<(CompileRequest, CompileResponse), Unjudged>>,
}

/// Why only the installed plan judged a label. The reason is absent where the
/// compiler cannot have loosened it.
type Unjudged = Option<&'static str>;

const FAILED: &str = "its source no longer compiles";
const NEWER: &str = "a newer compiler made that plan";
const UNKNOWN: &str = "that plan is not known to come from its source";

pub(crate) enum Work {
    Save(Box<Result<Save, CompileError>>),
    Merge(
        usize,
        Vec<(
            commonfabric_core_ir::bundle::SourceBundle,
            Option<Installed>,
        )>,
    ),
}

/// A version that a save replaces, with its stored source.
pub(crate) struct Installed {
    pub lineage: LineageId,

    /// The plan and those of the patterns that it creates. Empty if this
    /// compiler made them, because their source then gives the same plans again.
    pub plans: Vec<ExecutablePlan>,

    pub source: commonfabric_core_store::binding::StoredSourceBundle,

    /// Its source or an owner states that no runtime update loosens it (LIFE-91).
    pub never_relax: bool,
}

/// What the compile of the installed source is for.
#[derive(Clone, Copy, PartialEq)]
enum Needed {
    /// Only the report of the save would say less without it.
    Report,

    /// The verdict on the save can depend on it.
    Verdict,
}

impl Installed {
    /// Returns for what the save needs the plan that the candidate's compiler
    /// makes of the installed source (LIFE-96). It does not need it unless a
    /// label differs or the compiler may loosen nothing, and unless the compiler
    /// is newer than the one that is known to have made the installed plan from
    /// this source. An older one would undo what the newer one tightened.
    fn needs_basis(&self, candidate: &CompileResponse) -> Result<Needed, Unjudged> {
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = candidate
        else {
            return Err(None);
        };
        if self.plans.is_empty() {
            return Err(None);
        }
        let decode = |bytes: &[u8], debug: &[u8]| decode_plan(&[bytes, debug].concat());
        let candidate = decode(&compiled.plan_bytes, &compiled.debug_frame).map_err(|_| None)?;
        let version = candidate.debug.ok_or(None)?.compiler_version;
        let installed = &self.source.compiler_version;
        let mut candidates = vec![candidate.executable];
        for link in &compiled.links {
            let link = decode(&link.plan_bytes, &link.debug_frame).map_err(|_| None)?;
            candidates.push(link.executable);
        }
        // Two patterns compare as different where their labels for a shared list
        // differ. The source then compiles once more than it has to.
        let difference = self.plans.iter().flat_map(|old| {
            let new = candidates.iter();
            new.map(move |new| label_difference(old, new))
        });
        let difference = difference.max().unwrap_or(LabelDifference::None);
        let needed = match difference {
            LabelDifference::Looser => Some(Needed::Verdict),
            _ if self.never_relax => Some(Needed::Verdict),
            LabelDifference::Stricter => Some(Needed::Report),
            LabelDifference::None => None,
        };
        let Some(needed) = needed.filter(|_| *installed != version) else {
            return Err(None);
        };
        if is_older(installed, &version) {
            Ok(needed)
        } else if is_older(&version, installed) {
            Err(Some(NEWER))
        } else {
            Err(Some(UNKNOWN))
        }
    }
}

/// A save to compile.
pub(crate) struct Save {
    request: CompileRequest,

    /// The stored source and lock that the save replaces. This is present only
    /// if the lock in `request` numbers sites by their order.
    stored: Option<CompileRequest>,

    installed: Option<Installed>,
}

impl Save {
    pub(super) fn new(
        live: &Live,
        peer: &Peer,
        bundle: &wire::SourceBundle,
        mode: wire::LockMode,
        claim: bool,
        options: &Options,
        installed: Option<Installed>,
    ) -> Result<Self, CompileError> {
        let mut request = request(bundle, mode, &options.edits)?;
        // A pattern can start in a space with the source and the lock from
        // another space. The installation refuses the save if this space has
        // the pattern, or if the plan is not the one that the caller has.
        let first = matches!(options.condition, Some(Condition::First));
        if first && claim && request.lock_mode == LockMode::Check {
            request.lock_mode = LockMode::Stored;
        }
        let lineage = request
            .lock
            .as_ref()
            .filter(|lock| request.lock_mode != LockMode::Init && lock.numbers_sites())
            .and_then(|lock| decode_hex(&lock.lineage))
            .map(LineageId);
        // Without an earlier source the author decides.
        let stored = lineage.and_then(|lineage| Self::stored(live, peer, lineage, options.branch));
        Ok(Self {
            request,
            stored,
            installed,
        })
    }

    /// Returns the source and the lock that a save of `lineage` replaces.
    fn stored(
        live: &Live,
        peer: &Peer,
        lineage: LineageId,
        branch: Option<u64>,
    ) -> Option<CompileRequest> {
        let actor = peer.session.principal;
        let Some(branch) = branch else {
            let (_, source) = live.core.source(actor, lineage).ok()?;
            return crate::source::stored_request(&source).ok();
        };
        let view = live.branch(peer, branch)?;
        let image = super::branch::Image::load(live, view).ok()?;
        let version = image.version(lineage)?;
        let id = version.bundle?;
        let (_, events) = live.core.branch_image(view.created_by, branch).ok()?;
        for (index, event) in events.iter().enumerate().rev() {
            let instance = Id::from_bytes(live.instance);
            let installed = core::decode_branch_installation(instance, event, index, |_| 0);
            if installed
                .ok()?
                .is_some_and(|i| i.saved.bundle_id == Some(id))
            {
                let bundle = &event.arguments.get(1)?.value;
                let bundle = commonfabric_core_ir::bundle::SourceBundle::decode(bundle).ok()?;
                return stored_request(bundle).ok();
            }
        }
        // The branch still has the version that it was forked with.
        let plan = PlanHash(version.hash);
        let source = live.core.saved_source(plan, id).ok()??;
        crate::source::stored_request(&source).ok()
    }

    /// Compiles the source. Requests, children and other calls that the lock
    /// only numbers first get their names from the source that the lock was made
    /// from.
    async fn compile(self, pool: &CompilePool, peer: &Peer) -> Compilation {
        let Self {
            mut request,
            stored,
            ..
        } = self;
        let run = |request: CompileRequest| wait(submit(pool, peer, &request));
        let before = stored.as_ref().and_then(|stored| stored.lock.clone());
        let locks = before.zip(request.lock.clone());
        let Some((mut stored, (before, mut lock))) = stored.zip(locks) else {
            return run(request).await;
        };
        let same =
            before == lock && stored.entry == request.entry && stored.modules == request.modules;
        if request.lock_mode == LockMode::Check && same {
            request.lock_mode = LockMode::Stored;
            return run(request).await;
        }
        stored.lock_mode = LockMode::NameSites;
        match run(stored).await {
            Ok((
                _,
                CompileResponse::Analyzed {
                    executable: Some(plan),
                    ..
                },
            )) => lock.take_site_names(&before, &plan.updated_lock, &request.edits),
            // An old source can fail with this compiler or exceed a new limit.
            // The author then decides which site continues which number.
            Ok(_) => return run(request).await,
            Err(error) if no_longer_compiles(&error) => return run(request).await,
            Err(error) => return Err(error),
        }
        if request.lock_mode != LockMode::Check {
            request.lock = Some(lock);
            return run(request).await;
        }
        // The lock keeps its numbers. They fit if they give the same plan as
        // the names, which show whether each request continues its own entry.
        let mut named = request.clone();
        named.lock = Some(lock);
        let named = run(named).await?;
        let Some(expected) = plan_hash(&named) else {
            return Ok(named);
        };
        let mut numbered = request.clone();
        numbered.lock_mode = LockMode::Stored;
        let numbered = run(numbered).await?;
        if plan_hash(&numbered) == Some(expected) {
            return Ok(numbered);
        }
        run(request).await
    }
}

fn plan_hash((_, response): &(CompileRequest, CompileResponse)) -> Option<[u8; 32]> {
    match response {
        CompileResponse::Analyzed {
            executable: Some(plan),
            ..
        } => Some(plan.plan_hash),
        _ => None,
    }
}

/// The request that compiles a source from a branch with the lock that the
/// branch stored beside it.
fn stored_request(
    bundle: commonfabric_core_ir::bundle::SourceBundle,
) -> Result<CompileRequest, CompileError> {
    let source = wire::SourceBundle {
        entry: bundle.entry,
        modules: bundle.modules,
        lock: bundle.lock,
    };
    let mut request = request(&source, wire::LockMode::Check, &[])?;
    request.lock_mode = LockMode::Stored;
    Ok(request)
}

/// An old source can fail with this compiler or exceed a new limit.
fn no_longer_compiles(error: &CompileError) -> bool {
    matches!(
        error,
        CompileError::SizeLimit
            | CompileError::MemoryLimit
            | CompileError::Timeout
            | CompileError::CompilerFailed
    )
}

/// Why the installed source gives no second plan, or the error that ends the save.
/// Where the compiler may loosen nothing, a compile that the server did not finish
/// ends the save, because the next one can succeed.
fn no_basis(
    error: CompileError,
    needed: Needed,
    never_relax: bool,
) -> Result<Unjudged, CompileError> {
    match error {
        CompileError::Timeout | CompileError::CompilerFailed if never_relax => Err(error),
        _ if no_longer_compiles(&error) => Ok(Some(FAILED)),
        _ if needed == Needed::Report => Ok(None),
        _ => Err(error),
    }
}

#[test]
fn an_unfinished_compile_ends_a_save_only_where_the_compiler_may_loosen_nothing() {
    use Needed::{Report, Verdict};
    let busy = || CompileError::Busy { retry_after_ms: 1 };
    for unfinished in [|| CompileError::Timeout, || CompileError::CompilerFailed] {
        assert!(matches!(
            no_basis(unfinished(), Verdict, false),
            Ok(Some(FAILED))
        ));
        assert!(no_basis(unfinished(), Verdict, true).is_err());
    }
    for never_relax in [false, true] {
        let refused = no_basis(CompileError::MemoryLimit, Verdict, never_relax);
        assert!(matches!(refused, Ok(Some(FAILED))));
        assert!(no_basis(busy(), Verdict, never_relax).is_err());
        assert!(matches!(no_basis(busy(), Report, never_relax), Ok(None)));
    }
}

async fn wait(submitted: Submitted) -> Compilation {
    submitted?
        .await
        .unwrap_or(Err(CompileError::CompilerFailed))
}

impl Work {
    pub(crate) async fn finish(self, pool: &CompilePool, peer: &Peer) -> Compilations {
        let mut results = Compilations::default();
        match self {
            Self::Save(save) => {
                results.save = Some(match *save {
                    Ok(save) => results.save(save, pool, peer).await,
                    Err(error) => Err(error),
                });
            }
            Self::Merge(len, bundles) => {
                results.branch_len = Some(len);
                for (bundle, installed) in bundles {
                    let Ok(hash) = bundle.hash() else {
                        continue;
                    };
                    if results.replays.contains_key(&hash.0) {
                        continue;
                    }
                    let result = match stored_request(bundle) {
                        Ok(request) => wait(submit(pool, peer, &request)).await,
                        Err(error) => Err(error),
                    };
                    let result = match result {
                        Ok(compiled) => results.judge(compiled, installed, pool, peer).await,
                        Err(error) => Err(error),
                    };
                    results.replays.insert(hash.0, result);
                }
            }
        }
        results
    }
}

impl Compilations {
    /// Check again under the writer, since the compiler ran outside it.
    pub(super) fn needs_retry(&self, statements: &std::collections::BTreeSet<LineageId>) -> bool {
        !self.without_basis.is_disjoint(statements)
    }

    async fn save(&mut self, mut save: Save, pool: &CompilePool, peer: &Peer) -> Compilation {
        let installed = save.installed.take();
        let compiled = save.compile(pool, peer).await?;
        self.judge(compiled, installed, pool, peer).await
    }

    /// Compiles the installed source again where the comparison with
    /// `compiled` can depend on it. If the server has no capacity for that and the
    /// verdict needs it, the save fails and the owner can send it again (`no_basis`).
    async fn judge(
        &mut self,
        (request, response): (CompileRequest, CompileResponse),
        installed: Option<Installed>,
        pool: &CompilePool,
        peer: &Peer,
    ) -> Compilation {
        let Some(installed) = installed else {
            return Ok((request, response));
        };
        let never_relax = installed.never_relax;
        let lineage = installed.lineage;
        let other_compiler = !installed.plans.is_empty();
        // This decodes a whole plan.
        let compare = move || (installed.needs_basis(&response), response, installed.source);
        let (needed, response, source) = tokio::task::spawn_blocking(compare)
            .await
            .map_err(|_| CompileError::CompilerFailed)?;
        let recompiled = match (needed, crate::source::stored_request(&source)) {
            (Err(why), _) => Err(why),
            (Ok(_), Err(_)) => Err(Some(FAILED)),
            (Ok(needed), Ok(again)) => match wait(submit(pool, peer, &again)).await {
                Ok(compiled) => Ok(compiled),
                Err(error) => Err(no_basis(error, needed, never_relax)?),
            },
        };
        if other_compiler && !never_relax && matches!(recompiled, Err(None | Some(FAILED))) {
            self.without_basis.insert(lineage);
        }
        self.recompiled.insert(source.bundle_hash, recompiled);
        Ok((request, response))
    }

    /// The plan that this compiler makes of an installed bundle.
    fn basis(&self, bundle: Option<[u8; 32]>) -> Result<Prepared, Unjudged> {
        let (request, response) = bundle
            .and_then(|hash| self.recompiled.get(&hash))
            .ok_or(Some(UNKNOWN))?
            .as_ref()
            .map_err(|why| *why)?;
        let CompileResponse::Analyzed {
            lineage,
            analysis,
            executable,
            ..
        } = checked_response(response.clone())
        else {
            return Err(Some(FAILED));
        };
        let compiled = NativeEmitter
            .emit(request, &lineage, &analysis, executable)
            .map_err(|_| Some(FAILED))?;
        Prepared::new(request, compiled).map_err(|_| Some(FAILED))
    }
}

#[test]
fn an_installed_source_that_no_longer_compiles_gives_no_basis() {
    let compiled = |source: &str| {
        let request = CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        };
        let response = commonfabric_core_compiler::compile_in_process(&request);
        (request, response)
    };
    let pattern = r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
export const App = pattern((s: PatternState<{title: string}>) => ({title: s.title}));"#;
    let (works, fails, exceeds, unknown) = ([1; 32], [2; 32], [3; 32], [4; 32]);
    let results = Compilations {
        recompiled: [
            (works, Ok(compiled(pattern))),
            (fails, Ok(compiled("export const App = missing();"))),
            (exceeds, Err(Some(FAILED))),
        ]
        .into(),
        ..Default::default()
    };
    assert!(results.basis(Some(works)).is_ok());
    for bundle in [fails, exceeds] {
        assert_eq!(results.basis(Some(bundle)).err(), Some(Some(FAILED)));
    }
    for bundle in [Some(unknown), None] {
        assert_eq!(results.basis(bundle).err(), Some(Some(UNKNOWN)));
    }
}

fn request(
    bundle: &wire::SourceBundle,
    mode: wire::LockMode,
    decisions: &[commonfabric_core_abi::administration::LockEdit],
) -> Result<CompileRequest, CompileError> {
    let lock = bundle
        .lock
        .as_deref()
        .map(|b| {
            std::str::from_utf8(b)
                .ok()
                .and_then(|s| PlanLock::parse(s).ok())
                .ok_or(CompileError::InvalidRequest)
        })
        .transpose()?;
    let mut edits = std::collections::BTreeMap::<_, commonfabric_core_compiler::lock::Edits>::new();
    for edit in decisions {
        let scope = edits.entry(edit.section.clone()).or_default();
        match &edit.rename_to {
            Some(to) => scope.renames.push((edit.name.clone(), to.clone())),
            None => scope.retire.push(edit.name.clone()),
        }
    }
    Ok(CompileRequest {
        entry: bundle.entry.clone(),
        modules: bundle.modules.clone(),
        lock,
        edits,
        lock_mode: match mode {
            wire::LockMode::Check => LockMode::Check,
            wire::LockMode::Init => LockMode::Init,
            wire::LockMode::Update => LockMode::Update,
        },
        limits: Default::default(),
    })
}

fn submit(pool: &CompilePool, peer: &Peer, request: &CompileRequest) -> Submitted {
    let bytes = request.encode().map_err(|_| CompileError::InvalidRequest)?;
    pool.submit_with(peer.session.principal, &bytes, true, |request, result| {
        Ok((request, result))
    })
}

fn diagnostics(entry: &str, items: Vec<Diagnostic>) -> Vec<wire::Diagnostic> {
    items
        .into_iter()
        .map(|d| wire::Diagnostic {
            file: if d.file.is_empty() {
                entry.into()
            } else {
                d.file
            },
            line: (d.line as u32).max(1),
            column: (d.column as u32).max(1),
            rule: d.rule,
            message: d.message,
            severity: match d.severity {
                Severity::Error => wire::Severity::Error,
                Severity::Notice => wire::Severity::Notice,
            },
        })
        .collect()
}

impl Live {
    /// Names each connected pattern whose calls end as `plan-changed` after
    /// this save, because the two patterns name the arguments of the verb
    /// differently. The save goes through (XSPACE-37).
    fn unmatched_calls(
        &self,
        actor: PrincipalId,
        installed: PlanHash,
        candidate: &ExecutablePlan,
        entry: &str,
    ) -> HostResult<Vec<wire::Diagnostic>> {
        let Some(program) = self.program(installed)? else {
            return Ok(Vec::new());
        };
        let current = program.declaration();
        let [old, new] = [&current.plan.interface, &candidate.interface];
        if old.verb_arguments == new.verb_arguments && old.member_arguments == new.member_arguments
        {
            return Ok(Vec::new());
        }
        // The save itself reports a plan that does not verify.
        let Ok(candidate) = verify_plan(candidate) else {
            return Ok(Vec::new());
        };
        let store = self.core.store();
        let calls =
            commonfabric_core_exec::upgrade::unmatched_calls(store, &current.plan, &candidate)?;
        if calls.is_empty() {
            return Ok(Vec::new());
        }
        let patterns = self.core.lineages(actor).map_err(|_| "Missing owner")?;
        let name = |lineage: LineageId| -> HostResult<String> {
            let pattern = patterns.iter().find(|pattern| pattern.lineage == lineage);
            let program = pattern.map(|pattern| self.program(pattern.plan_hash));
            Ok(match program.transpose()?.flatten() {
                Some(program) => {
                    let name = &program.declaration().name;
                    format!("'{}'", name.rsplit('#').next().unwrap_or(name))
                }
                None => "a connected pattern".into(),
            })
        };
        calls
            .into_iter()
            .map(|call| {
                let verb = String::from_utf16_lossy(&call.verb.to_utf16());
                Ok(wire::Diagnostic {
                    file: entry.into(),
                    line: 1,
                    column: 1,
                    rule: "XSPACE-38".into(),
                    severity: wire::Severity::Notice,
                    message: format!(
                        "The arguments of '{verb}' in {} have other names in {}. Calls between \
                         these patterns end as plan-changed until both use the same names.",
                        name(call.provider)?,
                        name(call.caller)?,
                    ),
                })
            })
            .collect()
    }

    pub(super) fn source_request(
        &mut self,
        peer: &Peer,
        message: &SourceMessage,
        o: &Options,
        mut compilations: Compilations,
    ) -> HostResult<(Option<Vec<u8>>, bool)> {
        let actor = peer.session.principal;
        let denied = (None, false);

        if let SourceMessage::FetchSource {
            request_id,
            plan_hash,
            ..
        } = message
        {
            if peer.verified.bounded() {
                return Ok(denied);
            }
            let hash = PlanHash(*plan_hash);
            let Ok(lineages) = self.core.lineages(actor) else {
                return Ok(denied);
            };
            let store = self.core.store();
            let record = self.core.installed_source(hash)?;
            let Some(v) = lineages.iter().find(|v| v.plan_hash == hash).or_else(|| {
                let bundle = record.as_ref()?.bundle_hash;
                lineages.iter().find(|v| v.bundle_id == Some(bundle))
            }) else {
                return Ok(denied);
            };
            let result = if let Some(record) = record {
                if store.source_bundle(hash)?.is_some() {
                    Fetched::read(store, hash).and_then(fetched)
                } else {
                    fetched(Fetched {
                        record,
                        history: vec![],
                    })
                }
                .map_err(|_| "Invalid source record")?
            } else {
                wire::SourceResult::NoSource
            };
            return Ok((
                SourceMessage::SourceReply {
                    seq: 1,
                    request_id: *request_id,
                    plan_hash: *plan_hash,
                    result,
                }
                .encode_with(&Options {
                    revision: Some(v.revision),
                    ..Default::default()
                }),
                false,
            ));
        }
        let SourceMessage::SavePattern {
            request_id,
            bundle,
            expected_plan_hash,
            ..
        } = message
        else {
            return Ok(denied);
        };
        let mut reply = Reply {
            entry: &bundle.entry,
            id: *request_id,
            options: Options {
                client_event_id: o.client_event_id.clone(),
                check: o.check,
                ..Default::default()
            },
            generation: self.generation,
        };
        if !peer.permits_save() {
            return Ok((
                reply.failure(ReasonClass::NotFound, SaveResult::Refused),
                false,
            ));
        }
        let key = content_hash(&[peer.id.as_slice(), &request_id.to_le_bytes()].concat());
        let event = o.client_event_id.as_deref().unwrap_or(&key);
        if !o.check {
            if let Some(id) = o.branch
                && let Some(core::Installation {
                    saved,
                    lock,
                    imports,
                }) = self.branch_install(peer, id, event)?
            {
                return Ok((reply.accepted(saved, lock, imports, vec![]), false));
            }
            let receipt = if o.branch.is_none() {
                match self.core.saved_receipt(actor, event) {
                    Ok(receipt) => receipt,
                    Err(AdminError::Save(reason)) => return Ok((reply.refusal(reason), false)),
                    Err(AdminError::Refused(class)) => {
                        return Ok((reply.failure(class, SaveResult::Refused), false));
                    }
                    Err(e) => return Err(format!("Save lookup failed: {e:?}").into()),
                }
            } else {
                None
            };
            if let Some(saved) = receipt {
                let (lock, imports) = self
                    .core
                    .save_files(actor, saved)
                    .map_err(|_| "Missing saved reply")?;
                return Ok((reply.accepted(saved, lock, imports, vec![]), false));
            }
        }
        let (request, response) = match compilations
            .save
            .take()
            .unwrap_or(Err(CompileError::Forbidden))
        {
            Ok(result) => result,
            Err(CompileError::Busy { retry_after_ms }) => {
                return Ok((
                    reply.encode(
                        SaveResult::Busy {
                            retry_after_ms: retry_after_ms as u32,
                        },
                        None,
                    ),
                    false,
                ));
            }
            Err(CompileError::InvalidRequest) => {
                return Ok((
                    reply.diagnostic("PLAN-11", "Invalid source request or lineage lock"),
                    false,
                ));
            }
            Err(CompileError::SizeLimit) => {
                return Ok((
                    reply.diagnostic("D16", "Source exceeds the server compiler limits"),
                    false,
                ));
            }
            Err(CompileError::Forbidden) => {
                return Ok((
                    reply.failure(ReasonClass::NotFound, SaveResult::Refused),
                    false,
                ));
            }
            Err(_) => return Ok((reply.encode(SaveResult::Fault, None), false)),
        };
        let compiled = match response {
            CompileResponse::Rejected(diagnostics) => Err(diagnostics),
            CompileResponse::Analyzed {
                lineage,
                bundle_hash,
                analysis,
                executable,
                diagnostics,
            } => {
                if request.bundle_hash().ok() != Some(bundle_hash) {
                    return Err("Compiler returned another bundle".into());
                }
                NativeEmitter
                    .emit(&request, &lineage, &analysis, executable)
                    .map(|plan| (plan, diagnostics))
            }
        };
        let (compiled, mut notices) = match compiled {
            Ok((plan, notices)) if notices.iter().all(|d| d.severity == Severity::Notice) => {
                (plan, diagnostics(&bundle.entry, notices))
            }
            Ok((_, errors)) | Err(errors) => {
                let failed = SaveResult::Rejected {
                    diagnostics: diagnostics(&bundle.entry, errors),
                };
                return Ok((reply.failure(ReasonClass::Invalid, failed), false));
            }
        };
        let mut prepared = match Prepared::new(&request, compiled) {
            Ok(prepared) => prepared,
            Err(error) => return Ok((reply.diagnostic("PLAN-7", error.to_string()), false)),
        };
        let mut installed = std::mem::take(&mut prepared.installed);
        let plans = prepared.plans()?;
        let lineage = plans.last().ok_or("No compiled root")?.plan.header.lineage;
        let image = match o.branch {
            None => None,
            Some(id) => {
                let view = self.branch(peer, id).ok_or("Missing branch")?;
                match super::branch::Image::load(self, view) {
                    Ok(image) => Some(image),
                    Err(AdminError::Refused(class)) => {
                        return Ok((reply.failure(class, SaveResult::Refused), false));
                    }
                    Err(_) => return Err("Missing branch projection".into()),
                }
            }
        };
        if !o.check
            && let Some(f) = self.core.store().list_follows()?.iter().find(|f| {
                f.status == core::following::Status::Active && f.target.lineage == lineage.0
            })
        {
            reply.options.report = Some(Report {
                refusal: Some("guard".into()),
                changes: vec![format!("Follow {}", hex(&f.follow_id))],
                ..Default::default()
            });
            return Ok((reply.encode(SaveResult::Refused, None), false));
        }
        let (current, prior) = if let Some(branch) = &image {
            let v = branch.version(lineage);
            let lock = v
                .and_then(|v| v.lock.as_deref())
                .map(|b| {
                    PlanLock::parse(std::str::from_utf8(b).map_err(|_| "Invalid lock")?)
                        .map_err(|_| "Invalid lock")
                })
                .transpose()?;
            (v.map(|v| (v.revision, v.hash, v.bundle)), lock)
        } else {
            let v = self
                .core
                .lineages(actor)
                .map_err(|_| "Missing owner")?
                .into_iter()
                .find(|v| v.lineage == lineage);
            let lock = if v.as_ref().is_some_and(|v| v.has_bundle) {
                let (_, source) = self
                    .core
                    .source(actor, lineage)
                    .map_err(|_| "Missing previous source")?;
                crate::source::decode_bundle(&source)
                    .map_err(|_| "Invalid previous bundle")?
                    .lock
            } else if let Some(lock) = self.core.lineage_lock(lineage)? {
                Some(
                    PlanLock::parse(std::str::from_utf8(&lock)?)
                        .map_err(|_| "Invalid lineage lock")?,
                )
            } else if v.as_ref().is_some_and(|v| v.plan_hash.0 == prepared.hash) {
                // A source-free installation has no previous lock. Only the
                // identical verified executable can establish its first lock.
                Some(prepared.lock.clone())
            } else {
                None
            };
            (v.map(|v| (v.revision, v.plan_hash.0, v.bundle_id)), lock)
        };
        let lock = prepared
            .lock
            .upgrade_snapshot()
            .map_err(|_| "Invalid lock")?;
        let previous = prior
            .as_ref()
            .map(PlanLock::upgrade_snapshot)
            .transpose()
            .map_err(|_| "Invalid previous lock")?;
        let created = parse_locks(self.core.created_locks(lineage)?);
        let created_locks = lock_snapshots(&created);
        let files = SourceFiles {
            entry: request.entry,
            modules: request
                .modules
                .into_iter()
                .map(commonfabric_core_ir::bundle::file_bytes)
                .collect::<std::result::Result<_, _>>()
                .map_err(|_| "Invalid bundle bytes")?,
            lock: prepared
                .lock
                .to_json()
                .map_err(|_| "Invalid compiler lock")?
                .into_bytes(),
        };
        let condition = match o.condition {
            Some(Condition::First) => SaveCondition::Absent,
            Some(Condition::ExpectedRevision(n)) => SaveCondition::Revision(n),
            _ => {
                return Ok((
                    reply.refusal(SaveRefusal::Condition {
                        present_revision: current.map(|v| v.0),
                    }),
                    false,
                ));
            }
        };
        let version = prepared.version.clone();
        let bundle = current.and_then(|v| v.2);
        let basis = if image
            .as_ref()
            .and_then(|image| image.version(lineage))
            .is_some_and(|version| version.executable.is_some())
        {
            Err(None)
        } else {
            compilations.basis(bundle)
        };
        let recompiled_created = basis.as_ref().map_or_else(|_| vec![], Prepared::created);
        let again = basis.as_ref().ok().map(Prepared::basis).transpose()?;
        let unjudged = basis.as_ref().err().copied().flatten();
        if let Some((why, version)) = unjudged.zip(current)
            && version.1 != prepared.hash
            && let Ok(plan) = self.core.plan(PlanHash(version.1))
            && self.core.never_relaxes(&plan).unwrap_or(true)
        {
            notices.push(unchecked(&files, why));
        }
        if peer.access(self) != Some(core::Role::Owner) {
            return Ok((
                reply.failure(ReasonClass::NotFound, SaveResult::Refused),
                false,
            ));
        }
        if compilations.needs_retry(
            self.core
                .runtime_update_statements(actor)
                .map_err(|_| "Missing owner")?,
        ) {
            return Ok((
                reply.encode(SaveResult::Busy { retry_after_ms: 1 }, None),
                false,
            ));
        }
        if o.branch.is_none()
            && let Some((_, hash, _)) = current
        {
            let root = plans.last().ok_or("No compiled root")?.plan;
            let found = with_plan_imports(&mut installed, || {
                self.unmatched_calls(actor, PlanHash(hash), root, &files.entry)
            });
            notices.extend(found?);
        }
        let source = || CompiledSave {
            plans: &plans,
            files: &files,
            compiler_version: &version,
            lock: &lock,
            previous_lock: previous.as_ref().map(|p| (bundle, p)),
            recompiled: bundle.zip(again.as_ref()).map(Basis::of),
            created: CreatedSources {
                locks: &created_locks,
                recompiled: &recompiled_created,
            },
            consumers: &[],
            diagnostics: vec![],
        };
        let result = with_plan_imports(&mut installed, || {
            self.core.save_authenticated(
                peer.session,
                SaveRequest {
                    client_event_id: event,
                    condition,
                    check: o.check,
                    branch: o.branch,
                    now_ms: now() as i64,
                    expected_plan_hash: expected_plan_hash.map(PlanHash),
                },
                peer.verified.save_signer(event),
                peer.provenance(),
                || peer.active(),
                || Ok(source()),
            )
        });
        let report = |comparison: &UpgradePlan| Report {
            plan_hash: Some(prepared.hash),
            changes: comparison
                .changes
                .iter()
                .map(|c| {
                    let cause = if comparison.by_runtime.contains(c) {
                        " (runtime update)"
                    } else {
                        ""
                    };
                    format!("{:?} {:?}{cause}", c.target, c.change)
                })
                .collect(),
            refusal: None,
        };
        let mut moved = false;
        let saved = match result {
            Ok(core::SaveResult::Checked(check)) => {
                reply.options.report = Some(report(&check.comparison));
                notices.extend(open_rows(&files, &check.comparison));
                let bytes = if let Some(r) = check.refusal {
                    reply.save_refusal(self.core.store(), r, &prepared.lock, unjudged)?
                } else {
                    reply.options.guests = guest_inventory(&plans);
                    reply.options.check_notices = notices;
                    reply.encode(SaveResult::Refused, None).or_else(|| {
                        reply.options.guests.clear();
                        reply.diagnostic("PLAN-104", "The guest report exceeds the reply limits")
                    })
                };
                return Ok((bytes, false));
            }
            Ok(core::SaveResult::Rehearsed(saved, comparison)) => {
                reply.options.report = Some(report(&comparison));
                notices.extend(open_rows(&files, &comparison));
                saved
            }
            Ok(core::SaveResult::Saved {
                saved,
                moved: created,
                comparison,
            }) => {
                moved = created;
                notices.extend(open_rows(&files, &comparison));
                saved
            }
            Err(AdminError::Save(SaveRefusal::Claim { actual })) => {
                return Ok((
                    reply.failure(
                        ReasonClass::Invalid,
                        SaveResult::Mismatch {
                            expected_plan_hash: expected_plan_hash.ok_or("Missing plan claim")?,
                            plan_hash: actual.0,
                            compiler_version: version,
                        },
                    ),
                    false,
                ));
            }
            Err(AdminError::Save(r)) => {
                let store = self.core.store();
                let bytes = reply.save_refusal(store, r, &prepared.lock, unjudged)?;
                return Ok((bytes, false));
            }
            Err(AdminError::Refused(ReasonClass::Invalid)) => {
                return Ok((
                    reply.diagnostic("PLAN-7", "The writer rejected the compiled declarations"),
                    false,
                ));
            }
            Err(AdminError::Refused(class)) => {
                return Ok((reply.failure(class, SaveResult::Refused), false));
            }
            // On a branch, the save itself is the commit.
            Err(
                AdminError::Store(binding::Error::WalBudgetExceeded)
                | AdminError::History(history::Error::Store(binding::Error::WalBudgetExceeded)),
            ) => return Ok((reply.refusal(SaveRefusal::TooLarge), false)),
            Err(e) => return Err(format!("Save failed: {e:?}").into()),
        };
        let running = self.core.running(lineage).map(|v| v.plan_hash);
        if o.branch.is_none() && running == Some(saved.plan_hash) {
            // The save is committed, so a failure here must not hide it.
            let told = with_plan_imports(&mut installed, || self.core.created_held_back(&source()))
                .map_err(Into::into)
                .and_then(|held| {
                    held.into_iter()
                        .map(|held| reply.held_back(self.core.store(), held, &prepared.lock))
                        .collect::<HostResult<Vec<_>>>()
                });
            match told {
                Ok(told) => notices.extend(told),
                Err(error) => eprintln!("Created instances of a save were not compared: {error}"),
            }
        }
        let links = prepared.declarations[..prepared.declarations.len() - 1]
            .iter()
            .map(|d| d.3)
            .collect();
        let bytes = reply
            .accepted(saved, files.lock, links, notices)
            .ok_or("Invalid save receipt")?;
        if o.branch.is_none() {
            // A changed plan can read the stored rows differently, so the
            // image reloads. Retiring an engine also closes the sockets
            // awaiting this receipt. A new lineage has no mounts. A
            // source-only save keeps the same executable under LIFE-56, and it
            // moves only instances that missed a version. The caller advances
            // the image past a save that changes neither.
            if moved || current.is_some_and(|(_, hash, _)| hash != prepared.hash) {
                self.retire_engine()?;
            }
            self.position = self
                .core
                .store()
                .reader()?
                .read(|s| Ok(s.image_positions()?.space_position + 1))?;
        }
        Ok((Some(bytes), true))
    }
}

/// Tells the owner that the save was accepted without the check that a statement of
/// LIFE-91 asks for.
fn unchecked(files: &SourceFiles, why: &str) -> wire::Diagnostic {
    wire::Diagnostic {
        file: files.entry.clone(),
        line: 1,
        column: 1,
        rule: "never-relax".into(),
        severity: wire::Severity::Notice,
        message: format!(
            "The source or an owner states that no runtime update loosens this pattern. \
             The server could not tell what the compiler loosened, because {why}. \
             It judged only the labels of stored rows"
        ),
    }
}

/// Tells the owner which new rules do not close the rows that are stored.
fn open_rows(files: &SourceFiles, comparison: &UpgradePlan) -> Vec<wire::Diagnostic> {
    let lock = std::str::from_utf8(&files.lock)
        .ok()
        .and_then(|json| PlanLock::parse(json).ok());
    let name = |target: &Target| {
        let lock = lock.as_ref()?;
        let find = |names: &std::collections::BTreeMap<String, u32>, id| {
            let mut names = names.iter();
            names.find_map(|(name, &n)| (n == id).then(|| name.clone()))
        };
        match *target {
            Target::Relation(r) | Target::Existence(r) | Target::Index(r, _) => {
                find(&lock.relations.active, r.0)
            }
            Target::Field(r, field) => {
                let relation = find(&lock.relations.active, r.0)?;
                let field = find(&lock.fields.get(&r.0)?.active, field.0)?;
                Some(format!("{relation}.{field}"))
            }
        }
    };
    let names: std::collections::BTreeSet<_> =
        comparison.open_to_reader.iter().filter_map(name).collect();
    names
        .into_iter()
        .map(|name| wire::Diagnostic {
            file: files.entry.clone(),
            line: 1,
            column: 1,
            rule: "stored-rows".into(),
            severity: wire::Severity::Notice,
            message: format!(
                "`{name}` now has `CurrentPrincipal` among its readers. On a read, that is \
                 the person who reads. So the rule alone closes neither the rows that are \
                 already stored nor a new row."
            ),
        })
        .collect()
}

type Declaration = (
    String,
    commonfabric_core_ir::plan::ExecutablePlan,
    Vec<u8>,
    [u8; 32],
);
type Imports = std::collections::BTreeMap<PlanHash, InstalledPlan>;
struct Prepared {
    installed: Imports,
    root: InstalledPlan,
    declarations: Vec<Declaration>,
    version: String,
    entry: String,
    hash: [u8; 32],
    lock: PlanLock,
}
impl Prepared {
    fn new(request: &CompileRequest, compiled: Box<CompiledPlan>) -> HostResult<Self> {
        if request.lock_mode.keeps_numbers()
            && request.lock.as_ref() != Some(&compiled.updated_lock)
        {
            return Err("Compiler changed a checked lock".into());
        }
        let mut installed = std::collections::BTreeMap::new();
        let mut declarations = vec![];
        let mut version = None;
        for (name, mut bytes, hash, debug) in compiled
            .links
            .into_iter()
            .map(|p| (p.root, p.plan_bytes, p.plan_hash, p.debug_frame))
            .chain([(
                compiled.root,
                compiled.plan_bytes,
                compiled.plan_hash,
                compiled.debug_frame,
            )])
        {
            let prefix = bytes.len();
            bytes.extend(&debug);
            let decoded = decode_plan(&bytes).map_err(|_| "Invalid compiler plan")?;
            let build = decoded
                .debug
                .ok_or("Missing compiler version")?
                .compiler_version;
            if version.replace(build.clone()).is_some_and(|v| v != build)
                || executable_hash(&decoded.executable).ok() != Some(PlanHash(hash))
                || hex(&decoded.executable.header.lineage.0) != compiled.updated_lock.lineage
            {
                return Err("Compiler output mismatch".into());
            }
            let targets = decoded
                .executable
                .sub_plans
                .values()
                .filter_map(|item| match item.target {
                    commonfabric_core_ir::plan::SubPlanTarget::Plan { hash } => Some(hash),
                    commonfabric_core_ir::plan::SubPlanTarget::Reference { .. } => None,
                })
                .collect::<std::collections::BTreeSet<_>>();
            let imports = targets
                .iter()
                .map(|id| installed.get(id))
                .collect::<Option<Vec<_>>>()
                .ok_or("Unverified compiler import")?;
            let plan =
                InstalledPlan::install_with_imports(&bytes[..prefix], PlanHash(hash), &imports)
                    .map_err(|error| format!("{name}: {error}"))?;
            if installed.insert(PlanHash(hash), plan).is_some() {
                return Err("Duplicate compiler declaration".into());
            }
            declarations.push((name, decoded.executable, debug, hash));
        }

        let root = installed
            .remove(&PlanHash(compiled.plan_hash))
            .ok_or("Missing compiled root")?;
        Ok(Self {
            root,
            installed,
            declarations,
            version: version.ok_or("No compiler version")?,
            entry: request.entry.clone(),
            hash: compiled.plan_hash,
            lock: compiled.updated_lock,
        })
    }

    /// The plans of the other patterns, by the path of their declaration.
    fn created(&self) -> Vec<(String, VerifiedPlan<'_>)> {
        let imports = self.declarations.iter();
        imports
            .filter_map(|(name, _, _, hash)| {
                let plan = self.installed.get(&PlanHash(*hash))?;
                Some((name.clone(), plan.verified()))
            })
            .collect()
    }

    /// Hands the declarations to `install` for a version that follows `current`
    /// and extends the lock of `request`. `stored` holds the files of a bundle
    /// that the space already has. Fails where the lock, the files or the
    /// declarations do not fit together.
    fn save<T>(
        mut self,
        request: CompileRequest,
        stored: Option<SourceFiles>,
        current: Option<Saved>,
        locks: &[([u8; 32], LockSnapshot<'_>)],
        install: impl FnOnce(CompiledSave<'_>) -> T,
    ) -> Result<T, &'static str> {
        let previous = request
            .lock
            .as_ref()
            .map(PlanLock::upgrade_snapshot)
            .transpose()
            .map_err(|_| "Invalid system lock")?;
        let mut imports = std::mem::take(&mut self.installed);
        let plans = self.plans().map_err(|_| "Invalid declaration")?;
        let lock = self
            .lock
            .upgrade_snapshot()
            .map_err(|_| "Invalid bundled lock")?;
        let files = match stored {
            Some(files) => files,
            None => SourceFiles {
                entry: request.entry,
                modules: request
                    .modules
                    .into_iter()
                    .map(commonfabric_core_ir::bundle::file_bytes)
                    .collect::<std::result::Result<_, _>>()
                    .map_err(|_| "Invalid bundle bytes")?,
                lock: self
                    .lock
                    .to_json()
                    .map_err(|_| "Invalid bundled lock")?
                    .into_bytes(),
            },
        };
        let compiled = CompiledSave {
            plans: &plans,
            files: &files,
            compiler_version: &self.version,
            lock: &lock,
            previous_lock: previous
                .as_ref()
                .map(|p| (current.and_then(|s| s.bundle_id), p)),
            recompiled: None,
            created: CreatedSources {
                locks,
                recompiled: &[],
            },
            consumers: &[],
            diagnostics: vec![],
        };
        Ok(with_plan_imports(&mut imports, || install(compiled)))
    }

    fn plans(&self) -> HostResult<Vec<SourcePlan<'_>>> {
        let plans = self
            .declarations
            .iter()
            .map(|(name, plan, debug, _)| {
                let (module, export) = name.split_once('#')?;
                Some(SourcePlan {
                    plan,
                    entry: if module == "entry" {
                        &self.entry
                    } else {
                        module
                    },
                    export,
                    debug: Some(debug),
                })
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("Invalid declaration")?;

        Ok(plans)
    }

    fn basis(&self) -> HostResult<Basis<'_>> {
        let mut imports = self.plans()?;
        imports.pop(); // The root is the last one.
        Ok(Basis {
            root: self.root.verified(),
            imports,
        })
    }
}

/// The compile of an installed source, as the core compares it with a save.
struct Basis<'a> {
    root: VerifiedPlan<'a>,
    imports: Vec<SourcePlan<'a>>,
}

impl<'a> Basis<'a> {
    fn of<'b>((bundle, basis): ([u8; 32], &'b Basis<'a>)) -> Recompiled<'b> {
        Recompiled {
            bundle,
            plan: &basis.root,
            imports: &basis.imports,
        }
    }
}

/// Identifies an installation that no client has sent.
fn host_event() -> HostResult<[u8; 32]> {
    let mut event = [0; 32];
    getrandom::fill(&mut event).map_err(|_| "Missing event randomness")?;
    Ok(event)
}

pub(super) struct Prior {
    hash: [u8; 32],
    lock: PlanLock,
}
type Previous = std::collections::BTreeMap<LineageId, Prior>;

impl Live {
    pub(super) fn previous_locks(&self, actor: core::PrincipalId) -> Result<Previous, AdminError> {
        let mut locks = Previous::new();
        for v in self.core.lineages(actor)? {
            if let Some(hash) = v.bundle_id {
                let (_, record) = self.core.source(actor, v.lineage)?;
                let lock = crate::source::decode_bundle(&record)
                    .ok()
                    .and_then(|b| b.lock)
                    .ok_or(call::ReasonClass::Invalid)?;
                locks.insert(v.lineage, Prior { hash, lock });
            }
        }
        Ok(locks)
    }
}

// Replay and system publication consume compiler responses without a save
// reply. An error still rules out installation, even alongside an executable.
fn checked_response(response: CompileResponse) -> CompileResponse {
    match response {
        CompileResponse::Analyzed { diagnostics, .. }
            if diagnostics.iter().any(|d| d.severity == Severity::Error) =>
        {
            CompileResponse::Rejected(diagnostics)
        }
        other => other,
    }
}

#[test]
fn replay_and_system_publication_refuse_analyzed_errors_but_allow_notices() {
    let diagnostic = |severity| Diagnostic {
        file: "main.tsx".into(),
        line: 2,
        column: 1,
        rule: "D18".into(),
        severity,
        message: "Refused path".into(),
    };
    let response = |diagnostics| CompileResponse::Analyzed {
        lineage: String::new(),
        bundle_hash: [0; 32],
        analysis: Default::default(),
        executable: None,
        diagnostics,
    };
    let notice = response(vec![diagnostic(Severity::Notice)]);
    assert_eq!(checked_response(notice.clone()), notice);
    let mixed = vec![diagnostic(Severity::Notice), diagnostic(Severity::Error)];
    assert_eq!(
        checked_response(response(mixed.clone())),
        CompileResponse::Rejected(mixed)
    );
}

/// The locks of the earlier sources whose instances a save can move. Instances
/// whose lock this server cannot read stay on their version.
fn parse_locks(locks: BTreeMap<[u8; 32], Vec<u8>>) -> Vec<([u8; 32], PlanLock)> {
    locks
        .into_iter()
        .filter_map(|(bundle, bytes)| {
            let lock = PlanLock::parse(std::str::from_utf8(&bytes).ok()?).ok()?;
            Some((bundle, lock))
        })
        .collect()
}

fn lock_snapshots(locks: &[([u8; 32], PlanLock)]) -> Vec<([u8; 32], LockSnapshot<'_>)> {
    locks
        .iter()
        .filter_map(|(bundle, lock)| Some((*bundle, lock.upgrade_snapshot().ok()?)))
        .collect()
}

pub(super) fn replay(
    save: Box<core::ReplaySave<'_>>,
    compilations: &Compilations,
    peer: &Peer,
    previous: &mut Previous,
) -> Result<commonfabric_core_store::log::EventOutcome, AdminError> {
    let invalid = |_| AdminError::Save(SaveRefusal::Compile);
    let bundle = save.bundle();
    let hash = bundle
        .hash()
        .map_err(|_| AdminError::Save(SaveRefusal::Compile))?;
    let (req, response) = compilations
        .replays
        .get(&hash.0)
        .cloned()
        .and_then(Result::ok)
        .ok_or(AdminError::Save(SaveRefusal::Compile))?;
    let CompileResponse::Analyzed {
        lineage,
        analysis,
        executable,
        bundle_hash,
        ..
    } = checked_response(response)
    else {
        return Err(AdminError::Save(SaveRefusal::Compile));
    };
    // The signature on the rehearsal records its origin. The principal
    // merging it must be able to install this save now (LIFE-22, LIFE-23).
    if req.bundle_hash().ok() != Some(bundle_hash) {
        return Err(call::ReasonClass::Invalid.into());
    }
    if !peer.active() {
        return Err(call::ReasonClass::ENDED.into());
    }
    if !peer.permits_save() {
        return Err(call::ReasonClass::SCOPE.into());
    }
    let compiled = NativeEmitter
        .emit(&req, &lineage, &analysis, executable)
        .map_err(|_| AdminError::Save(SaveRefusal::Compile))?;
    let mut compiled = Prepared::new(&req, compiled).map_err(invalid)?;
    let mut installed = std::mem::take(&mut compiled.installed);
    let plans = compiled.plans().map_err(invalid)?;
    let lineage = plans
        .last()
        .ok_or(call::ReasonClass::Invalid)?
        .plan
        .header
        .lineage;
    let files = SourceFiles {
        entry: req.entry,
        modules: req
            .modules
            .into_iter()
            .map(commonfabric_core_ir::bundle::file_bytes)
            .collect::<std::result::Result<_, _>>()
            .map_err(|_| AdminError::Save(SaveRefusal::Compile))?,
        lock: bundle.lock.clone().ok_or(call::ReasonClass::Invalid)?,
    };
    let hash = files.record(&compiled.version)?.bundle_hash;
    let lock = compiled
        .lock
        .upgrade_snapshot()
        .map_err(|_| call::ReasonClass::Invalid)?;
    let bundle_before = previous.get(&lineage).map(|p| p.hash);
    let basis = compilations.basis(bundle_before).ok();
    let recompiled_created = basis.as_ref().map_or_else(Vec::new, Prepared::created);
    let again = basis.as_ref().map(Prepared::basis).transpose();
    let again = again.map_err(invalid)?;
    let previous_lock = previous
        .get(&lineage)
        .map(|p| p.lock.upgrade_snapshot().map(|v| (p.hash, v)))
        .transpose()
        .map_err(|_| call::ReasonClass::Invalid)?;
    let created = parse_locks(save.created_locks(lineage)?);
    let created_locks = lock_snapshots(&created);
    let result = with_plan_imports(&mut installed, || {
        save.install(
            || peer.active(),
            || {
                Ok(CompiledSave {
                    plans: &plans,
                    files: &files,
                    compiler_version: &compiled.version,
                    lock: &lock,
                    previous_lock: previous_lock.as_ref().map(|(h, v)| (Some(*h), v)),
                    recompiled: bundle_before.zip(again.as_ref()).map(Basis::of),
                    created: CreatedSources {
                        locks: &created_locks,
                        recompiled: &recompiled_created,
                    },
                    consumers: &[],
                    diagnostics: vec![],
                })
            },
        )
    })?;
    previous.insert(
        lineage,
        Prior {
            hash,
            lock: compiled.lock,
        },
    );
    Ok(result)
}

impl Live {
    /// Resolves the bundled plan against IDs reserved by earlier releases.
    /// Fails with a `SystemRefusal` where the pattern does not compile over the
    /// installed lock.
    pub(super) fn compile_system(
        &self,
        pattern: &super::system::Pattern,
    ) -> HostResult<(CompileRequest, Box<CompiledPlan>)> {
        let lineage = pattern.plan.header.lineage;
        let mut request = pattern.request.clone();
        request.lock = self
            .core
            .lineage_lock(lineage)?
            .map(|bytes| {
                PlanLock::parse(&String::from_utf8_lossy(&bytes))
                    .map_err(|e| SystemRefusal::compile(format!("Invalid system lock: {e:?}")))
            })
            .transpose()?;
        let compiled = if let Some(lock) = &request.lock {
            request.lock_mode = LockMode::Update;
            request.edits = pattern.edits_for(lock);
            let response = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                commonfabric_core_compiler::compile_in_process(&request)
            }))
            .map_err(|_| SystemRefusal::compile("The compiler failed"))?;
            match checked_response(response) {
                CompileResponse::Analyzed {
                    executable: Some(compiled),
                    ..
                } => compiled,
                CompileResponse::Rejected(diagnostics) => {
                    let detail = report(&diagnostics);
                    let detail = format!("Cannot extend the deployment's system lock: {detail}");
                    return Err(SystemRefusal::compile(detail).into());
                }
                CompileResponse::Analyzed {
                    executable: None, ..
                } => {
                    let detail = "Cannot extend the deployment's system lock: no executable";
                    return Err(SystemRefusal::compile(detail).into());
                }
            }
        } else {
            Box::new(pattern.compiled.clone())
        };
        Ok((request, compiled))
    }

    /// Installs a bundled compile through the same owner, lock and revision
    /// checks as a signed save. Fails with a `SystemRefusal` where these refuse
    /// it, and with another error where the storage fails.
    pub(super) fn save_system(
        &mut self,
        session: core::Session,
        lineage: LineageId,
        request: CompileRequest,
        compiled: Box<CompiledPlan>,
    ) -> HostResult<()> {
        let current = self.core.running(lineage);
        let prepared = Prepared::new(&request, compiled).map_err(SystemRefusal::compile)?;
        let hash = PlanHash(prepared.hash);
        let event = host_event()?;
        let created = parse_locks(self.core.created_locks(lineage)?);
        let created_locks = lock_snapshots(&created);
        let result = prepared
            .save(request, None, current, &created_locks, |compiled| {
                let request = SaveRequest {
                    client_event_id: &event,
                    condition: current.map_or(SaveCondition::Absent, |v| {
                        SaveCondition::Revision(v.revision)
                    }),
                    check: false,
                    branch: None,
                    now_ms: now() as i64,
                    expected_plan_hash: Some(hash),
                };
                self.core.save(session, request, || Ok(compiled))
            })
            .map_err(SystemRefusal::compile)?;
        match result {
            Ok(core::SaveResult::Saved { .. }) => Ok(()),
            Err(AdminError::Save(reason)) => Err(SystemRefusal::save(reason).into()),
            Err(AdminError::Refused(class)) => Err(SystemRefusal::class(class).into()),
            Err(AdminError::Store(binding::Error::WalBudgetExceeded)) => {
                Err(SystemRefusal::save(SaveRefusal::TooLarge).into())
            }
            // Only a save on a branch returns the errors of its history.
            other => Err(format!("System save failed: {other:?}").into()),
        }
    }

    /// Installs the plan that this server compiled from the stored bundle of
    /// `running` (LIFE-90). Returns why the space does not take the plan.
    pub(crate) fn install_recompiled(
        &mut self,
        running: Saved,
        installed: binding::StoredSourceBundle,
        request: CompileRequest,
        compiled: Box<CompiledPlan>,
    ) -> HostResult<Result<Saved, Declined>> {
        let declined = |reason: &str| Ok(Err(Declined::from(reason.to_owned())));
        let prepared = match Prepared::new(&request, compiled) {
            Ok(prepared) => prepared,
            Err(error) => {
                // The server's log gets this without the pattern's name.
                let error = error.to_string();
                return declined(error.rsplit(": ").next().unwrap_or_default());
            }
        };
        if running.bundle_id != Some(installed.bundle_hash) {
            return declined("The bundle differs from the running plan's source");
        }
        if !is_older(&installed.compiler_version, &prepared.version) {
            return declined("The plan is not from an older compiler");
        }
        if prepared.hash == running.plan_hash.0 {
            return declined("This compiler gives the same plan");
        }
        let head = |space: &core::SpaceInstance| -> HostResult<_> {
            Ok(space.store().reader()?.read(|s| s.image_positions())?)
        };
        let before = head(&self.core)?.batch;
        // The lock can be formatted otherwise than this server writes it.
        let files = installed.files;
        let event = host_event()?;
        let created = parse_locks(self.core.created_locks(running.lineage)?);
        let created_locks = lock_snapshots(&created);
        let result = prepared.save(request, files, Some(running), &created_locks, |compiled| {
            self.core
                .install_recompiled(running, &event, now() as i64, compiled)
        });
        let result = match result {
            Ok(result) => {
                result.map_err(|error| format!("Installing a recompiled plan failed: {error:?}"))?
            }
            Err(reason) => return declined(reason),
        };
        let head = head(&self.core)?;
        if result.is_ok() {
            self.position = head.space_position + 1;
        } else if head.batch != before {
            // The recorded refusal of an oversized commit takes a batch, which
            // the image must hold.
            self.retire_engine()?;
        }
        Ok(result)
    }
}

/// Returns the plan that the compiler made for `request`, or its errors.
pub(crate) fn emitted(
    request: &CompileRequest,
    response: CompileResponse,
) -> Result<Box<CompiledPlan>, String> {
    match checked_response(response) {
        CompileResponse::Rejected(errors) => Err(report(&errors)),
        CompileResponse::Analyzed { bundle_hash, .. }
            if request.bundle_hash().ok() != Some(bundle_hash) =>
        {
            Err("The compiler returned another bundle".into())
        }
        CompileResponse::Analyzed {
            lineage,
            analysis,
            executable,
            ..
        } => NativeEmitter
            .emit(request, &lineage, &analysis, executable)
            .map_err(|errors| report(&errors)),
    }
}

fn report(errors: &[Diagnostic]) -> String {
    let lines = errors.iter().map(|d| {
        format!(
            "{}:{}:{} [{}] {}",
            d.file, d.line, d.column, d.rule, d.message
        )
    });
    lines.collect::<Vec<_>>().join("; ")
}

/// The rule that refused a save, with a message for its author. A condition on
/// the revision has neither.
fn diagnosis(reason: SaveRefusal) -> Option<(&'static str, String)> {
    let (rule, message) = match reason {
        SaveRefusal::Created { reason, .. } => (
            created_rule(reason),
            "A pattern that the source creates has instances that cannot take this version",
        ),
        SaveRefusal::Condition { .. } => return None,
        SaveRefusal::Upgrade(error) => return Some(("upgrade", format!("{error:?}"))),
        SaveRefusal::MigrationRequired => (
            "migration-required",
            "The schema change requires a migration",
        ),
        SaveRefusal::HeldBack {
            difference,
            by_owner,
            by_source,
        } => {
            let Difference { kind, part, at } = difference;
            let at = at.map(|at| format!(" {at}")).unwrap_or_default();
            let who = match (by_owner, by_source) {
                (true, false) => {
                    "An owner states that no runtime update loosens this pattern. \
                     `cf runtime-updates SPACE LINEAGE allow` withdraws that"
                }
                (true, true) => {
                    "The source and an owner state that no runtime update loosens this. \
                     `cf runtime-updates SPACE LINEAGE allow` withdraws only what the \
                     owner states"
                }
                (false, _) => "The source states that no runtime update loosens this",
            };
            let message = format!(
                "The compiler and not the source changed this: {}, at {part}{at}. {who}. \
                 A source that states the stricter form itself can be saved",
                kind.name(),
            );
            return Some(("never-relax", message));
        }
        SaveRefusal::TooLarge => (
            "commit-pages",
            "The save is larger than one commit can hold",
        ),
        SaveRefusal::Compile => ("compile", "The source could not be compiled"),
        SaveRefusal::Claim { .. } => (
            "claim",
            "The expected plan hash differs from the compiled plan",
        ),
    };
    Some((rule, message.into()))
}

/// `/health` returns the same rules for the server's own patterns.
#[test]
fn a_refused_save_reports_its_class_and_rule() {
    use commonfabric_core_verify::upgrade::compare::Kind;
    let rejected = |rule: &'static str, message: &'static str| Some((rule, message));
    for (reason, class, revision, expected) in [
        (
            SaveRefusal::Condition {
                present_revision: Some(4),
            },
            "guard",
            Some(4),
            None,
        ),
        (
            SaveRefusal::Upgrade(UpgradeRejection::InvalidLock),
            "invalid",
            None,
            rejected("upgrade", "InvalidLock"),
        ),
        (
            SaveRefusal::MigrationRequired,
            "invalid",
            None,
            rejected(
                "migration-required",
                "The schema change requires a migration",
            ),
        ),
        (
            SaveRefusal::HeldBack {
                difference: Difference {
                    kind: Kind::Writers,
                    part: "handler",
                    at: Some(5),
                },
                by_owner: false,
                by_source: true,
            },
            "invalid",
            None,
            rejected(
                "never-relax",
                "The compiler and not the source changed this: writers, at handler 5. \
                 The source states that no runtime update loosens this. \
                 A source that states the stricter form itself can be saved",
            ),
        ),
        (
            SaveRefusal::TooLarge,
            "budget",
            None,
            rejected(
                "commit-pages",
                "The save is larger than one commit can hold",
            ),
        ),
        (
            SaveRefusal::Compile,
            "invalid",
            None,
            rejected("compile", "The source could not be compiled"),
        ),
        (
            SaveRefusal::Claim {
                actual: PlanHash([1; 32]),
            },
            "invalid",
            None,
            rejected(
                "claim",
                "The expected plan hash differs from the compiled plan",
            ),
        ),
    ] {
        let mut reply = Reply {
            entry: "main.tsx",
            id: 1,
            options: Options::default(),
            generation: 1,
        };
        let bytes = reply.refusal(reason).unwrap();
        let (message, options) = SourceMessage::decode_with(&bytes).unwrap();
        let SourceMessage::SavePatternResult { result, .. } = message else {
            panic!("{message:?}")
        };
        assert_eq!(options.revision, revision);
        assert_eq!(options.report.unwrap().refusal.as_deref(), Some(class));
        match (result, expected) {
            (SaveResult::Refused, None) => {}
            (SaveResult::Rejected { diagnostics }, Some(expected)) => {
                let [only] = &diagnostics[..] else {
                    panic!("{diagnostics:?}")
                };
                assert_eq!((only.rule.as_str(), only.message.as_str()), expected);
            }
            (result, _) => panic!("{result:?}"),
        }
    }
}

/// Why a bundled pattern does not replace its installed version. That version
/// and its rows are unchanged.
#[derive(Clone, Debug)]
pub(super) struct SystemRefusal {
    /// The rule that a signed save of the pattern would report, or the class of
    /// a refusal without one. It names no part of the pattern.
    pub rule: &'static str,

    detail: String,
}

impl SystemRefusal {
    fn compile(detail: impl std::fmt::Display) -> Self {
        Self {
            rule: "compile",
            detail: detail.to_string(),
        }
    }

    fn save(reason: SaveRefusal) -> Self {
        let class = reason.class();
        diagnosis(reason).map_or_else(
            || Self::class(class),
            |(rule, detail)| Self { rule, detail },
        )
    }

    fn class(class: ReasonClass) -> Self {
        Self {
            rule: class.name(),
            detail: "The save was refused".into(),
        }
    }
}

impl std::fmt::Display for SystemRefusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "[{}] {}", self.rule, self.detail)
    }
}

impl std::error::Error for SystemRefusal {}
