//! Propagates source influences independently of the verifier. Static
//! confidentiality decisions belong to the kernel, including public joins.

use crate::{
    Diagnostic as Error, Severity,
    explanation::{Report, SourceRange},
    limits::Budget,
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_kernel as kernel;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub enum Decision {
    Allowed,
    Refused,
    DecidedAtRunTime,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Influence {
    pub file: String,
    pub start: u32,
    pub length: u32,
    pub function: u32,
    pub read: String,
    pub location: String,
    pub calls: Vec<String>,
    pub input: Option<u32>,
    pub policy: Option<u32>,
    pub dynamic: bool,
}

/// The file, start, length and name of a read. A read has the same place in
/// every value that holds it.
pub(crate) type ReadPlace = (String, u32, u32, String);

impl Influence {
    pub(crate) fn place(&self) -> ReadPlace {
        (
            self.file.clone(),
            self.start,
            self.length,
            self.read.clone(),
        )
    }

    /// Whether this read, made on every path, is the read that `other` makes on
    /// some of them. The two are neighbors in the order of influences, because
    /// `dynamic` is the last field.
    fn covers(&self, other: &Self) -> bool {
        let Self {
            file,
            start,
            length,
            function,
            read,
            location,
            calls,
            input,
            policy,
            dynamic,
        } = self;
        !dynamic
            && other.dynamic
            && (start, length, function) == (&other.start, &other.length, &other.function)
            && (input, policy) == (&other.input, &other.policy)
            && (file, read, location, calls)
                == (&other.file, &other.read, &other.location, &other.calls)
    }
}

// Branches share immutable read locations and call paths. The work
// budget counts one 64-bit reference per copied entry on every target.
// Verdict construction charges the full strings when it materializes them.
pub(crate) const TRACE_ENTRY_WORK: usize = crate::places::ENTRY_WORK;

pub(crate) type Trace = BTreeSet<Rc<Influence>>;

/// Joins the branch at a site with that of the earlier passes of its loops. A
/// read made on every path covers the same read made on some of them.
pub(crate) fn control<'t>(
    branch: &'t Trace,
    earlier: &Trace,
    file: &str,
    budget: &mut Budget,
) -> Result<Cow<'t, Trace>, Error> {
    if earlier.is_empty() {
        return Ok(Cow::Borrowed(branch));
    }
    budget.charge(file, TRACE_ENTRY_WORK * (branch.len() + earlier.len()))?;
    let covered = |read: &Rc<Influence>| {
        let before = branch.range::<Rc<Influence>, _>(..read).next_back();
        before.is_some_and(|certain| certain.covers(read))
    };
    let earlier = earlier.iter().filter(|read| !covered(read));
    Ok(Cow::Owned(branch.iter().chain(earlier).cloned().collect()))
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct Verdict {
    pub function: u32,
    pub block_path: Vec<u32>,
    pub instruction: u32,
    pub sink: String,
    pub location: String,
    pub value: Vec<Influence>,
    pub destination: Vec<Influence>,
    pub branch: Vec<Influence>,
    pub decision: Decision,
}

pub(crate) fn location(d: &Error) -> String {
    format!("{}:{}:{}", d.file, d.line, d.column)
}

#[derive(Clone)]
pub(crate) struct Assignment {
    pub span: crate::spans::Span,
    pub field: String,
    pub calls: Vec<Rc<SourceRange>>,
}

#[derive(Clone)]
pub(crate) struct Sink {
    pub write: bool,
    pub membership: bool,
    /// The write depends on the label of the value that it replaces.
    pub observes_replaced: bool,
    /// Only a direct assignment to the current handler's state.
    pub direct: Option<Assignment>,
    pub site: InstructionSite,
    pub name: String,
    pub at: Error,
    pub value: Trace,
    pub destination: Trace,
    pub branch: Trace,
    /// The branch at the end of the earlier passes of the loops around a write.
    /// The first pass writes without these reads, so they cannot refuse the
    /// write here. The final branch of the handler has them, and admission
    /// checks each write against that one.
    pub earlier: Rc<Trace>,
    pub ceiling: Vec<PolicyId>,
    /// The writer policy of the field or collection membership being changed.
    pub writers: Option<PolicyId>,
    pub dynamic: bool,
}

/// All the writes of a handler, including its helper invocations, share
/// admission. A handler without a path report still has a final branch
/// trace and the operands of its staged changes. The final branch also holds
/// what the earlier passes of each loop read.
#[derive(Clone, Copy)]
pub(crate) struct Batch<'a> {
    report: Option<&'a Report>,
    restricted: bool,
    live_admission: bool,
}

impl<'a> Batch<'a> {
    pub(crate) fn new(
        report: Option<&'a Report>,
        branch: &Trace,
        sinks: &[Sink],
        bindings: &BTreeMap<InputId, Trace>,
        budget: &mut Budget,
    ) -> Result<Self, Error> {
        let mut restricted = false;
        // Some writes observe the label of the value that they replace.
        // Different ceilings can then make even two constant writes depend
        // on live storage. The source report sees only declared reads.
        let mut writes = sinks.iter().filter(|s| s.write);
        let mut live_admission = sinks.iter().any(|s| s.observes_replaced)
            && writes
                .next()
                .is_some_and(|first| writes.any(|s| s.ceiling != first.ceiling));
        for read in branch.iter().chain(
            sinks
                .iter()
                .flat_map(|s| s.value.iter().chain(&s.destination).chain(&s.branch)),
        ) {
            budget.charge(&read.file, 1)?;
            restricted |= read.dynamic || read.policy.is_some();
            if let Some(origins) = read.input.and_then(|id| bindings.get(&InputId(id))) {
                budget.charge(&read.file, origins.len())?;
                live_admission |= origins.iter().any(|i| i.dynamic || i.policy.is_some());
            }
        }
        Ok(Self {
            report,
            restricted,
            live_admission,
        })
    }
}

/// The declared part of a source read or write. A variable read can have
/// both a fixed lower bound and an additional label supplied at run time.
#[derive(Debug)]
pub(crate) struct DeclaredLabel {
    pub(crate) fixed: Option<kernel::Label>,
    pub(crate) runtime: bool,
    /// Number of clauses, alternatives and parameter bytes in the fixed part.
    pub(crate) work: usize,
}

impl DeclaredLabel {
    pub(crate) const RUNTIME: Self = Self {
        fixed: None,
        runtime: true,
        work: 0,
    };

    /// Projects a portable policy with the same fixed subset as emission.
    pub(crate) fn from_policy(policy: &PolicyDef, runtime: bool) -> Self {
        let Some(fixed) = label(policy) else {
            return Self::RUNTIME;
        };
        let mut work = 0;
        for clause in &policy.confidentiality.clauses {
            work += 1;
            for atom in &clause.alternatives {
                if let Some((kind, source)) = atom.caveat() {
                    work += 1 + kind.len() + source.len();
                    continue;
                }
                let [AtomParameter::Principal { value }] = atom.parameters.as_slice() else {
                    return Self::RUNTIME;
                };
                work += 1 + value.index_key().len();
            }
        }
        Self {
            fixed: Some(fixed),
            runtime,
            work,
        }
    }
}

fn label(policy: &PolicyDef) -> Option<kernel::Label> {
    if policy.integrity != IntegrityExpr::None
        || policy.authorized_writers.is_some()
        || policy.authorship.is_some()
        || policy.represented_principal.is_some()
    {
        return None;
    }
    confidentiality(policy)
}

fn confidentiality(policy: &PolicyDef) -> Option<kernel::Label> {
    lower_bound(policy, false)
}

fn lower_bound(policy: &PolicyDef, public_destination: bool) -> Option<kernel::Label> {
    let mut confidentiality = vec![];
    for clause in &policy.confidentiality.clauses {
        let mut alternatives = vec![];
        for atom in &clause.alternatives {
            if let Some((kind, source)) = atom.caveat() {
                alternatives.push(kernel::Atom::caveat(kind, source)?);
                continue;
            }
            let name = match atom.parameters.as_slice() {
                [AtomParameter::Principal { value }] => {
                    std::str::from_utf8(value.index_key()).ok()?.to_owned()
                }
                // For a public destination the choice of reader cannot affect
                // the kernel's verdict. A concrete identity is unnecessary.
                [
                    AtomParameter::Context {
                        value: ContextValue::Principal,
                    }
                    | AtomParameter::Input { .. },
                ] if public_destination => "viewer".to_owned(),
                _ => return None,
            };
            alternatives.push(match atom.kind {
                atom_kind::USER => kernel::Atom::User(name),
                atom_kind::SERVICE => kernel::Atom::Service(name),
                atom_kind::DISPLAYABLE_TO_USER => kernel::Atom::DisplayableToUser(name),
                _ => return None,
            });
        }
        confidentiality.push(alternatives);
    }
    Some(kernel::Label {
        confidentiality,
        integrity: vec![],
    })
}

/// Whether a declared policy keeps a value from some reader, whoever views it.
pub(crate) fn restricts_readers(policy: &PolicyDef) -> bool {
    !policy.confidentiality.clauses.is_empty()
}

pub(crate) fn readers<'a>(labels: impl Iterator<Item = &'a kernel::Label>) -> String {
    let clauses = labels
        .flat_map(|l| &l.confidentiality)
        .map(|clause| {
            clause
                .iter()
                .map(|atom| format!("{atom:?}"))
                .collect::<Vec<_>>()
                .join(" or ")
        })
        .collect::<BTreeSet<_>>();
    if clauses.is_empty() {
        "public".into()
    } else {
        clauses.into_iter().collect::<Vec<_>>().join(" and ")
    }
}

/// The shared lock makes input IDs unique across the bundle. The caller
/// already expanded its own inputs, so each binding needs one lookup.
pub(crate) fn expand(
    trace: &mut Trace,
    bindings: &BTreeMap<InputId, Trace>,
    budget: &mut crate::limits::Budget,
) -> Result<(), Error> {
    let mut inherited = Trace::new();
    for read in trace.iter() {
        if let Some(source) = read.input.and_then(|id| bindings.get(&InputId(id))) {
            for origin in source {
                budget.charge(
                    &read.file,
                    128 + origin.file.len() + origin.read.len() + origin.location.len(),
                )?;
                let mut origin = origin.as_ref().clone();
                // Function IDs and instruction paths are local to the child.
                origin.function = read.function;
                origin.calls.clone_from(&read.calls);
                inherited.insert(Rc::new(origin));
            }
        }
    }
    trace.extend(inherited);
    Ok(())
}

/// The reads that a value certainly has, with those of the inputs it holds.
/// A read in `partial` might belong to another part of the same record or list.
pub(crate) fn whole(
    mut value: Trace,
    partial: &BTreeSet<ReadPlace>,
    bindings: &BTreeMap<InputId, Trace>,
    budget: &mut Budget,
) -> Result<Trace, Error> {
    value.retain(|read| partial.is_empty() || !partial.contains(&read.place()));
    expand(&mut value, bindings, budget)?;
    Ok(value)
}

/// Whether a declared policy lets everyone read.
pub(crate) fn is_public(policy: &PolicyDef) -> bool {
    lower_bound(policy, true)
        .is_some_and(|label| kernel::can_write(&label, &kernel::Label::default()))
}

/// A property of a component that takes public data only.
pub(crate) struct PublicProperty {
    pub name: String,
    pub at: Error,
    pub value: Trace,
    /// The reads decide that the component is there, and not what it gets.
    pub place: bool,
}

/// The first read whose declared readers are never everyone.
fn private_read<'t>(
    definitions: &PlanTable<PolicyId, PolicyDef>,
    value: &'t Trace,
) -> Option<&'t Rc<Influence>> {
    value.iter().find(|read| {
        read.policy
            .and_then(|id| lower_bound(&definitions[&PolicyId(id)], true))
            .is_some_and(|label| !kernel::can_write(&label, &kernel::Label::default()))
    })
}

/// An element for public data that is computed after other values.
pub(crate) struct Late {
    pub name: String,
    pub at: Error,
    /// What it shows, or what decides that it is there.
    pub value: Trace,
    /// The reads in the label of the run by then.
    pub before: Trace,
}

/// Says which elements get the label of a private value that is computed before
/// them. The page then leaves the element out, although it shows none of it.
pub(crate) fn late_elements(
    definitions: &PlanTable<PolicyId, PolicyDef>,
    elements: Vec<Late>,
    partial: &BTreeSet<ReadPlace>,
    bindings: &BTreeMap<InputId, Trace>,
    budget: &mut Budget,
) -> Result<Vec<Error>, Error> {
    let mut notices = vec![];
    for Late {
        name,
        mut at,
        value,
        mut before,
    } in elements
    {
        budget.charge(&at.file, value.len() + before.len())?;
        let value = whole(value, partial, bindings, budget)?;
        if private_read(definitions, &value).is_some() {
            continue;
        }
        // These reads follow each part of a record or list by itself.
        expand(&mut before, bindings, budget)?;
        if let Some(read) = private_read(definitions, &before) {
            at.severity = crate::Severity::Notice;
            at.rule = "CLIENT-62".into();
            at.message = format!(
                "{name} can be missing for a person who has a value in {} at {}. It takes public \
                 data only, and the page computes it after a choice that depends on that value, \
                 which is Confidential. Put {name} before that choice",
                read.read, read.location
            );
            notices.push(at);
        }
    }
    Ok(notices)
}

/// Refuses a value with a read whose declared readers are never everyone. The
/// property could never show it: the server refuses the whole page, and in a
/// nested pattern the browser leaves the property empty. Labels known only at
/// run time, and `partial` reads, are left to the server and the browser.
pub(crate) fn check_public(
    definitions: &PlanTable<PolicyId, PolicyDef>,
    properties: Vec<PublicProperty>,
    partial: &BTreeSet<ReadPlace>,
    bindings: &BTreeMap<InputId, Trace>,
    budget: &mut Budget,
) -> Result<(), Error> {
    for PublicProperty {
        name,
        mut at,
        value,
        place,
    } in properties
    {
        budget.charge(&at.file, value.len())?;
        let value = whole(value, partial, bindings, budget)?;
        if let Some(read) = private_read(definitions, &value) {
            at.message = if place {
                format!(
                    "{name} hands out what it gets, and so also whether and when it is drawn. A \
                     condition, a list or a choice of handlers around it reads {} at {}, which \
                     is Confidential. Put it outside of them, or let public data decide",
                    read.read, read.location
                )
            } else {
                format!(
                    "{name} takes public data only, but this value reads {} at {}, which is \
                     Confidential. Show it as text instead, or leave it out of {name}",
                    read.read, read.location
                )
            };
            return Err(at);
        }
    }
    Ok(())
}

pub(crate) fn check(
    definitions: &PlanTable<PolicyId, PolicyDef>,
    sinks: Vec<Sink>,
    guest: bool,
    bindings: &BTreeMap<InputId, Trace>,
    sources: &BTreeMap<FunctionId, Batch<'_>>,
    budget: &mut crate::limits::Budget,
) -> Result<Vec<Verdict>, Error> {
    let mut out = vec![];
    for mut sink in sinks {
        let batch = sources.get(&sink.site.function);
        let source = match (batch.and_then(|b| b.report), &sink.direct) {
            (Some(report), Some(site)) => report.assignment(&sink.at.file, site, budget)?,
            _ => None,
        };
        let write = sink.write;
        let linked = sink
            .value
            .iter()
            .chain(&sink.branch)
            .chain(sink.earlier.iter())
            .chain(&sink.destination)
            .any(|read| {
                read.input
                    .is_some_and(|id| bindings.contains_key(&InputId(id)))
            });
        let local = if linked {
            // A dynamic argument must never mask a forbidden local flow.
            let local = verdict(
                definitions,
                sink.clone(),
                guest,
                source.as_ref(),
                None,
                budget,
            )?;
            for trace in [&mut sink.value, &mut sink.branch, &mut sink.destination] {
                expand(trace, bindings, budget)?;
            }
            if !sink.earlier.is_empty() {
                // The writes of one pass share this trace, so this copies it.
                budget.charge(&sink.at.file, TRACE_ENTRY_WORK * sink.earlier.len())?;
                expand(Rc::make_mut(&mut sink.earlier), bindings, budget)?;
            }
            source.is_some().then_some(local)
        } else {
            None
        };
        let mut result = verdict(
            definitions,
            sink,
            guest,
            source.as_ref(),
            local.as_ref().map(|v| (v, bindings)),
            budget,
        )?;
        if write
            && result.decision == Decision::Allowed
            && let Some(batch) = batch
            && (batch.live_admission
                || source
                    .and_then(|write| write.admitted())
                    .map_or(batch.restricted, |admitted| !admitted))
        {
            result.decision = Decision::DecidedAtRunTime;
        }
        out.push(result);
    }
    Ok(out)
}

fn verdict(
    definitions: &PlanTable<PolicyId, PolicyDef>,
    sink: Sink,
    guest: bool,
    source_write: Option<&crate::explanation::CheckedWrite<'_>>,
    linked: Option<(&Verdict, &BTreeMap<InputId, Trace>)>,
    budget: &mut crate::limits::Budget,
) -> Result<Verdict, Error> {
    let mut at = sink.at;
    let branch = control(&sink.branch, &sink.earlier, &at.file, budget)?;
    let inputs = sink
        .value
        .iter()
        .chain(&sink.branch)
        .chain(&sink.destination);
    let mut work = 0usize;
    for read in sink.value.iter().chain(&*branch).chain(&sink.destination) {
        work = work.saturating_add(
            128 + read.file.len()
                + read.read.len()
                + read.calls.iter().map(String::len).sum::<usize>(),
        );
    }
    budget.charge(&at.file, work)?;
    let dynamic = sink.dynamic || inputs.clone().any(|i| i.dynamic);
    let ids = inputs
        .clone()
        .filter_map(|i| i.policy.map(PolicyId))
        .collect::<BTreeSet<_>>();
    let labels = ids
        .iter()
        .copied()
        .chain(sink.ceiling.iter().copied())
        .map(|id| label(&definitions[&id]))
        .collect::<Vec<_>>();
    let policies = labels
        .iter()
        .map(|l| {
            l.as_ref().map_or(
                kernel::DeclaredPolicy::Runtime,
                kernel::DeclaredPolicy::ConfidentialityOnly,
            )
        })
        .collect::<Vec<_>>();
    let terms = (0..labels.len())
        .map(|i| kernel::LabelExpr::Declared(i as u32))
        .collect::<Vec<_>>();
    let (src, dst) = terms.split_at(terms.len() - sink.ceiling.len());
    let source = if dynamic {
        kernel::LabelExpr::Dynamic
    } else {
        kernel::LabelExpr::Join(src)
    };
    let answer = kernel::check_flows(&policies, &[(&source, &kernel::LabelExpr::Join(dst))])
        .map_err(|_| at.clone())?;
    // Integrity and runtime-dependent inputs cannot relax a known lower
    // bound on confidentiality. Only a fully known ceiling decides this.
    let known_refusal = sink.write
        && answer[0] == kernel::FlowVerdict::NotStatic
        && labels[src.len()..].iter().all(Option::is_some)
        && inputs
            .clone()
            .filter_map(|read| read.policy)
            .filter_map(|id| {
                lower_bound(
                    &definitions[&PolicyId(id)],
                    guest
                        && labels[src.len()..]
                            .iter()
                            .flatten()
                            .all(|l| l.confidentiality.is_empty()),
                )
            })
            .any(|lower| {
                let ceiling = labels[src.len()..]
                    .iter()
                    .flatten()
                    .fold(kernel::Label::default(), |a, b| kernel::join_labels(&a, b));
                !kernel::can_write(&lower, &ceiling)
            });
    let mut decision = match answer[0] {
        _ if known_refusal => Decision::Refused,
        kernel::FlowVerdict::Allowed => Decision::Allowed,
        kernel::FlowVerdict::NotStatic => Decision::DecidedAtRunTime,
        kernel::FlowVerdict::Refused => Decision::Refused,
    };
    // An output is no write. It carries the label of what it shows, so without
    // declared readers of its own, the kernel decides where somebody reads it.
    if decision == Decision::Refused && !sink.write && sink.ceiling.is_empty() {
        decision = Decision::DecidedAtRunTime;
    }
    // A join can include a read from an arm that never reaches the
    // assignment. Ask the kernel again with the emitted policies on a
    // reaching path. The full traces and executable claims stay intact.
    if decision == Decision::Refused
        && let Some(write) = source_write
        && !guest
        && !sink.dynamic
        && sink.destination.is_empty()
        && let Some(skipped) = write.skipped_reads(budget)?
    {
        // Select in the child's source coordinates before expanding the
        // bindings. Two reads may inherit the same origin from a parent.
        let keep = |read: &Influence| {
            read.input.is_none()
                || !skipped.contains(&(
                    read.file.as_str(),
                    read.start,
                    read.length,
                    read.read.as_str(),
                ))
        };
        let mut retained = BTreeSet::new();
        if let Some((local, bindings)) = linked {
            for read in local.value.iter().chain(&local.branch).filter(|i| keep(i)) {
                retained.extend(read.policy.map(PolicyId));
                if let Some(origins) = read.input.and_then(|id| bindings.get(&InputId(id))) {
                    budget.charge(&at.file, 16 * origins.len())?;
                    retained.extend(origins.iter().filter_map(|i| i.policy.map(PolicyId)));
                }
            }
        } else {
            retained.extend(
                inputs
                    .clone()
                    .filter(|i| keep(i))
                    .filter_map(|i| i.policy.map(PolicyId)),
            );
        }
        if retained.len() < ids.len() && retained.is_subset(&ids) {
            let terms = ids
                .iter()
                .enumerate()
                .filter_map(|(index, id)| {
                    retained
                        .contains(id)
                        .then_some(kernel::LabelExpr::Declared(index as u32))
                })
                .collect::<Vec<_>>();
            if matches!(
                kernel::check_flows(
                    &policies,
                    &[(
                        &kernel::LabelExpr::Join(&terms),
                        &kernel::LabelExpr::Join(dst)
                    )]
                )
                .map_err(|_| at.clone())?
                .as_slice(),
                [kernel::FlowVerdict::Allowed]
            ) {
                decision = Decision::DecidedAtRunTime;
            }
        }
    }
    if decision == Decision::Refused {
        let mut message = format!(
            "{} at {} refused by the kernel (destination readers {})",
            sink.name,
            location(&at),
            readers(labels[src.len()..].iter().flatten())
        );
        for (kind, trace) in [
            ("value", &sink.value),
            ("branch", &sink.branch),
            ("destination", &sink.destination),
        ] {
            for i in trace {
                message.push_str(&format!(
                    ". {kind} reads {} at {}{} (readers {})",
                    i.read,
                    i.location,
                    if i.calls.is_empty() {
                        String::new()
                    } else {
                        format!(" via {}", i.calls.join(" → "))
                    },
                    readers(
                        i.policy
                            .and_then(|p| confidentiality(&definitions[&PolicyId(p)]))
                            .iter()
                    )
                ));
            }
        }
        let target = labels[src.len()..]
            .iter()
            .flatten()
            .fold(kernel::Label::default(), |a, b| kernel::join_labels(&a, b));
        let mut source = None;
        use crate::advice::ReadRole;
        for (trace, role) in [
            (&sink.value, ReadRole::Value),
            (&sink.destination, ReadRole::Destination),
            (&sink.branch, ReadRole::Branch),
        ] {
            if let Some(i) = trace.iter().find(|i| {
                i.policy
                    .and_then(|id| {
                        lower_bound(
                            &definitions[&PolicyId(id)],
                            guest && target.confidentiality.is_empty(),
                        )
                    })
                    .is_some_and(|label| !kernel::can_write(&label, &target))
            }) {
                source = Some((i.read.as_str(), role));
                break;
            }
        }
        let place = sink.name.strip_prefix("write to ").unwrap_or(&sink.name);
        let fix = crate::advice::write(place, source, sink.membership);
        at.message = format!("{message}. {fix}");
        at.severity = Severity::Error;
        return Err(at);
    }
    let branch = match branch {
        Cow::Borrowed(_) => sink.branch,
        Cow::Owned(joined) => joined,
    };
    Ok(Verdict {
        function: sink.site.function.0,
        block_path: sink.site.block_path,
        instruction: sink.site.instruction,
        location: location(&at),
        sink: sink.name,
        value: sink.value.into_iter().map(Rc::unwrap_or_clone).collect(),
        destination: sink
            .destination
            .into_iter()
            .map(Rc::unwrap_or_clone)
            .collect(),
        branch: branch.into_iter().map(Rc::unwrap_or_clone).collect(),
        decision,
    })
}

/// Computes the transitive contract in callee-first order. An arm forwards
/// its parent's slots and a call remaps each reference to the caller's slot.
pub(crate) fn derive(
    plan: &ExecutablePlan,
    block: &Block,
) -> Result<(EffectSummary, PlanKeys<FunctionId>), Error> {
    let mut effects = EffectSummary::default();
    let mut calls = PlanKeys::new();
    // Compaction renumbers an arm's arguments independently of its parent.
    let mut blocks = vec![(
        block,
        (0..block.parameters.len() as u32)
            .map(ValueId)
            .collect::<Vec<_>>(),
    )];
    while let Some((b, origins)) = blocks.pop() {
        let origin = |id: ValueId| origins.get(id.0 as usize).copied().unwrap_or(id);
        let forward = |args: &[ValueId]| args.iter().copied().map(origin).collect::<Vec<_>>();
        let mut types = b.parameters.clone();
        for ins in &b.instructions {
            if let Some(ty) = ins.result {
                types.push(ty)
            }
            match &ins.operation {
                Operation::Library { op, arguments, .. } if op.is_text_field() => {
                    let reference = arguments[0];
                    let TypeDef::Reference {
                        kind: RefKind::FieldRef { field, .. } | RefKind::Writable { field, .. },
                    } = plan.types[types[reference.0 as usize].0 as usize]
                    else {
                        return Err(Error::error(
                            "",
                            "PLAN-45",
                            "expected a text field reference",
                        ));
                    };
                    effects
                        .reads
                        .through_parameters
                        .entry(ParameterId(origin(reference).0))
                        .or_default()
                        .insert(field);
                }
                Operation::FieldGet { reference } | Operation::FieldSet { reference, .. } => {
                    let ty = types[reference.0 as usize];
                    let TypeDef::Reference {
                        kind: RefKind::Writable { field, .. } | RefKind::FieldRef { field, .. },
                    } = plan.types[ty.0 as usize]
                    else {
                        return Err(Error::error("", "PLAN-45", "unresolved field parameter"));
                    };
                    let through = if matches!(ins.operation, Operation::FieldGet { .. }) {
                        &mut effects.reads.through_parameters
                    } else {
                        &mut effects.writes_through_parameters
                    };
                    through
                        .entry(ParameterId(origin(*reference).0))
                        .or_default()
                        .insert(field);
                }
                Operation::RowProbe { row, field, .. }
                | Operation::RowGet { row, field }
                | Operation::RowSet { row, field, .. } => {
                    let ty = types[row.0 as usize];
                    let row_type = match plan.types[ty.0 as usize] {
                        TypeDef::Reference {
                            kind: RefKind::RowRef { row_type },
                        } => row_type,
                        _ => ty,
                    };
                    if ty != row_type {
                        for (i, &param) in block.parameters.iter().enumerate() {
                            if param == ty {
                                let through = if matches!(ins.operation, Operation::RowSet { .. }) {
                                    &mut effects.writes_through_parameters
                                } else {
                                    &mut effects.reads.through_parameters
                                };
                                through
                                    .entry(ParameterId(i as u32))
                                    .or_default()
                                    .insert(*field);
                            }
                        }
                    }
                    for (&relation, def) in &plan.relations {
                        if def.row_type == row_type {
                            let access = FieldUse {
                                relation,
                                field: *field,
                            };
                            if matches!(ins.operation, Operation::RowSet { .. }) {
                                effects.writes.insert(access);
                            } else {
                                effects.reads.relations.insert(relation);
                                effects.reads.fields.insert(access);
                            }
                        }
                    }
                }
                Operation::RowRemove { row } | Operation::RowMoveAfter { row, .. } => {
                    if let TypeDef::Reference {
                        kind: RefKind::RowRef { row_type },
                    } = plan.types[types[row.0 as usize].0 as usize]
                    {
                        effects.removes.extend(
                            plan.relations
                                .iter()
                                .filter(|(_, def)| def.row_type == row_type)
                                .map(|(&id, _)| id),
                        );
                    }
                }
                Operation::Block { arm } => blocks.push((&arm.body, forward(&arm.arguments))),
                Operation::Loop { body, initial } => blocks.push((body, forward(initial))),
                Operation::Switch { arms, default, .. } => {
                    blocks.extend(arms.values().map(|a| (&a.body, forward(&a.arguments))));
                    if let Some(a) = default {
                        blocks.push((&a.body, forward(&a.arguments)))
                    }
                }
                Operation::Query { query, .. } => {
                    effects.reads.queries.insert(*query);
                }
                Operation::Request { rule, .. } => {
                    effects.reads.queries.insert(plan.rules[rule].query);
                    let relation = RelationId(rule.0);
                    effects.reads.relations.insert(relation);
                    effects.reads.fields.insert(FieldUse {
                        relation,
                        field: plan.response_field(*rule).expect("request rule"),
                    });
                }
                Operation::SendVerb { reference, .. } => {
                    effects.sends.insert(EventTarget::VerbParameter {
                        parameter: ParameterId(origin(*reference).0),
                    });
                }
                Operation::InstanceCreate { sub_plan, .. }
                | Operation::InstanceCreateRef { sub_plan, .. } => {
                    effects.creates_instances.insert(*sub_plan);
                }
                Operation::Space { action, .. } => {
                    effects.sends.insert(EventTarget::Space { action: *action });
                }
                Operation::SendMember {
                    interface, verb, ..
                } => {
                    effects.sends.insert(EventTarget::Member {
                        interface: *interface,
                        verb: *verb,
                    });
                }
                Operation::Send { handler, .. } => {
                    effects
                        .sends
                        .insert(EventTarget::Handler { handler: *handler });
                }
                Operation::Enqueue { effect, .. } => {
                    effects.effects.insert(*effect);
                }
                Operation::RowCreate { relation, .. } => {
                    effects.creates.insert(*relation);
                }
                Operation::Context { value } => {
                    effects.context.insert(value.clone());
                }
                Operation::RowSeek {
                    relation, index, ..
                } => {
                    effects.reads.relations.insert(*relation);
                    if let IndexDef::Ordered { keys } = &plan.relations[relation].indexes[index] {
                        for key in keys {
                            if let OrderColumn::Field { field } = key.column {
                                effects.reads.fields.insert(FieldUse {
                                    relation: *relation,
                                    field,
                                });
                            }
                        }
                    }
                }
                Operation::RowResolve { relation, .. } | Operation::RowScan { relation } => {
                    effects.reads.relations.insert(*relation);
                }
                Operation::If { yes, no, .. } => {
                    blocks.extend([yes, no].map(|a| (&a.body, forward(&a.arguments))));
                }
                Operation::ArraySort {
                    compare: function,
                    captures: arguments,
                    ..
                }
                | Operation::Call {
                    function,
                    arguments,
                } => {
                    calls.insert(*function);
                    let e = &plan.functions[function.0 as usize].effects;
                    effects.context.extend(e.context.iter().cloned());
                    effects.creates.extend(&e.creates);
                    effects.creates_instances.extend(&e.creates_instances);
                    effects.effects.extend(&e.effects);
                    effects.sends.extend(e.sends.iter().cloned());
                    effects.writes.extend(e.writes.iter().cloned());
                    effects.removes.extend(&e.removes);
                    effects.reads.queries.extend(&e.reads.queries);
                    effects.reads.relations.extend(&e.reads.relations);
                    effects.reads.fields.extend(e.reads.fields.iter().cloned());
                    for (from, to) in [
                        (
                            &e.reads.through_parameters,
                            &mut effects.reads.through_parameters,
                        ),
                        (
                            &e.writes_through_parameters,
                            &mut effects.writes_through_parameters,
                        ),
                    ] {
                        for (p, fields) in from {
                            let offset = if matches!(ins.operation, Operation::ArraySort { .. }) {
                                2
                            } else {
                                0
                            };
                            let arg = (p.0 as usize)
                                .checked_sub(offset)
                                .and_then(|i| arguments.get(i))
                                .ok_or_else(|| {
                                    Error::error("", "PLAN-45", "missing reference argument")
                                })?;
                            // A resolved local handle has no parameter number. Its
                            // stored fields are covered by the callee's relation
                            // effects. Keep possible parameter origins as for RowGet.
                            if (arg.0 as usize) < b.parameters.len()
                                && (origin(*arg).0 as usize) < block.parameters.len()
                            {
                                to.entry(ParameterId(origin(*arg).0))
                                    .or_default()
                                    .extend(fields);
                            } else {
                                for (i, &ty) in block.parameters.iter().enumerate() {
                                    if ty == types[arg.0 as usize] {
                                        to.entry(ParameterId(i as u32)).or_default().extend(fields);
                                    }
                                }
                            }
                        }
                    }
                }
                _ => {}
            }
        }
    }
    Ok((effects, calls))
}

/// A scalar function depends on its parameters. Stored-row access, mutation
/// and context can also introduce labels at run time.
pub(crate) fn result(body: &Block, effects: &EffectSummary) -> LabelExpr {
    if effects != &EffectSummary::default() {
        return LabelExpr::Dynamic;
    }
    LabelExpr::Join {
        terms: (0..body.parameters.len() as u32)
            .map(|p| LabelExpr::Param {
                parameter: ParameterId(p),
            })
            .collect(),
    }
}

/// Helpers are specialized at each call. A shared projection can have
/// multiple callers after column pruning, so resolve the outermost call
/// against the function of the particular output.
pub(crate) fn debug(plan: &ExecutablePlan, flows: &[Verdict], notices: &[Error]) -> DebugInfo {
    let mut callers = BTreeMap::<FunctionId, Vec<InstructionSite>>::new();
    for (index, f) in plan.functions.iter().enumerate() {
        let mut todo = vec![(vec![], &f.body)];
        while let Some((path, block)) = todo.pop() {
            for (i, ins) in block.instructions.iter().enumerate() {
                match &ins.operation {
                    Operation::Block { arm } => {
                        let mut nested = path.clone();
                        nested.extend([i as u32, 0]);
                        todo.push((nested, &arm.body));
                    }
                    Operation::Loop { body, .. } => {
                        let mut nested = path.clone();
                        nested.extend([i as u32, 0]);
                        todo.push((nested, body));
                    }
                    Operation::Switch { arms, default, .. } => {
                        for (&tag, arm) in arms {
                            let mut nested = path.clone();
                            nested.extend([i as u32, tag]);
                            todo.push((nested, &arm.body));
                        }
                        if let Some(arm) = default {
                            let mut nested = path.clone();
                            nested.extend([i as u32, arms.len() as u32]);
                            todo.push((nested, &arm.body));
                        }
                    }
                    Operation::Call { function, .. } => {
                        callers.entry(*function).or_default().push(InstructionSite {
                            function: FunctionId(index as u32),
                            block_path: path.clone(),
                            instruction: i as u32,
                        })
                    }
                    Operation::If { yes, no, .. } => {
                        for (arm, body) in [&yes.body, &no.body].into_iter().enumerate() {
                            let mut nested = path.clone();
                            nested.extend([i as u32, arm as u32]);
                            todo.push((nested, body));
                        }
                    }
                    _ => {}
                }
            }
        }
    }
    let mut files = Vec::new();
    let mut spans = Vec::new();
    let mut influences = PlanMap::new();
    for v in flows {
        let mut reads = vec![];
        for (kind, trace) in [
            (InfluenceKind::Value, &v.value),
            (InfluenceKind::Branch, &v.branch),
            (InfluenceKind::Destination, &v.destination),
        ] {
            for read in trace {
                let file = files
                    .iter()
                    .position(|f| f == &read.file)
                    .unwrap_or_else(|| {
                        files.push(read.file.clone());
                        files.len() - 1
                    });
                let mut function = FunctionId(read.function);
                let mut call_chain = vec![];
                for _ in &read.calls {
                    let Some(sites) = callers.get(&function) else {
                        break;
                    };
                    let site = sites
                        .iter()
                        .find(|site| site.function.0 == v.function)
                        .unwrap_or(&sites[0]);
                    call_chain.push(site.clone());
                    function = site.function;
                }
                call_chain.reverse();
                reads.push(commonfabric_core_ir::plan::Influence {
                    span: spans.len() as u32,
                    kind: kind.clone(),
                    call_chain,
                });
                spans.push(SourceSpan {
                    file: file as u32,
                    start: read.start,
                    length: read.length,
                });
            }
        }
        influences.insert(
            InstructionSite {
                function: FunctionId(v.function),
                block_path: v.block_path.clone(),
                instruction: v.instruction,
            },
            reads,
        );
    }
    DebugInfo {
        compiler_version: crate::VERSION.to_string(),
        files,
        spans,
        influences,
        diagnostics: notices
            .iter()
            .map(|n| Diagnostic {
                severity: DiagnosticSeverity::Notice,
                message: format!("{} {} {}", location(n), n.rule, n.message),
                span: None,
                related: vec![],
            })
            .collect(),
        author_names: PlanMap::new(),
    }
}
