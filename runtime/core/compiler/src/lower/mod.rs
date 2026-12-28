//! Builds the plan from resolved declarations. Durable IDs are assigned
//! before emitting references to them, including event and output bindings.

use crate::{
    CompiledPlan, Diagnostic as Error, PlanLock, Severity,
    ast_lib::ast::*,
    emit,
    flow::{self, Influence, Sink, Trace},
    lock::{self, Declarations},
    resolve::{Body, Graph, PatternHandlers, Result},
    spans::{GetSpan, Span},
    types::{Field, Fields, Key, TIME, Ty, UNKNOWN},
};
use commonfabric_core_ir::plan::*;
use std::{
    collections::{BTreeMap as Map, BTreeSet as Set},
    rc::Rc,
};

mod arrays;
mod bytes;
mod composition;
mod data;
mod derived;
mod effects;
mod first_rows;
mod function;
mod interface;
mod issue;
mod iteration;
mod json;
mod null;
mod period;
mod query;
mod records;
mod removal;
mod schema;
mod sites;
mod temporal;
mod text;
mod view;
use crate::LinkedPlan;
use crate::types::matches::Group;
use commonfabric_core_verify::{InstalledPlan, PlanRejection, VerifiedPlan};
use composition::{Application, Pattern, declarations, entry, order};
use first_rows::{Columns, FirstRows};
use function::{Binding, Frame, Value};

// Input flows travel from callers to children. Hashes become available
// in the other direction, after the child passes verification.
struct PendingUse {
    site: SiteId,
    target: String,
    bindings: Map<InputId, commonfabric_core_ir::plan::Binding>,
    mode: SubPlanMode,
    /// Where the pattern is written as an element of a view.
    element: Option<DrawnPart>,
}

/// A pattern that is written as an element of a view.
struct DrawnPart {
    file: String,
    span: Span,
    stored: Vec<StoredField>,
    /// The `PerSession` fields that the page does not pass.
    own: Vec<(String, InputId)>,
    gets_list: bool,
}

/// A field of a drawn pattern that a handler of it cannot use yet.
struct StoredField {
    name: String,
    inputs: Vec<InputId>,
    /// The rows of a list.
    relation: Option<RelationId>,
}

impl StoredField {
    fn used_by(&self, handler: &HandlerDef, plan: &ExecutablePlan) -> bool {
        let effects = &plan.functions[handler.function.0 as usize].effects;
        let fields = effects.reads.fields.iter().chain(&effects.writes);
        // The compiler leaves a field out of the state if the handler only declares it.
        handler.state.values().any(|id| self.inputs.contains(id))
            || (effects.reads.relations.iter())
                .chain(&effects.creates)
                .chain(&effects.removes)
                .chain(fields.map(|field| &field.relation))
                .any(|id| self.relation == Some(*id))
    }
}

/// The rule for the storage of a pattern that a page draws.
const PART_STATE: &str = "DATA-36";

/// What decides whether the browser or the server can draw a pattern with all the
/// patterns in it.
#[derive(Default)]
struct Parts {
    /// A pattern, and its field that only the browser has.
    keeps: Option<(String, String)>,
    /// A pattern, and what it needs that only the server has.
    served: Option<(String, &'static str)>,
}

impl Parts {
    /// Of the pattern `part` itself, where a page draws it.
    fn of(part: &str, drawn: &DrawnPart, target: &ExecutablePlan) -> Self {
        let mut own = drawn.own.iter();
        let kept = own.find(|(_, id)| target.inputs.contains_key(id));
        let served = if drawn.gets_list {
            Some("gets a list")
        } else if target.has_verb_input() {
            Some("gets a `Verb`")
        } else if target.reads_membership() {
            Some("reads who is in the space")
        } else if !target.interface.reviewed_writers.is_empty() {
            Some("has a field that only a reviewed control writes")
        } else {
            (target.checked_destinations()).then_some("shows a link, a title or an image")
        };
        Self {
            keeps: kept.map(|(field, _)| (part.into(), field.clone())),
            served: served.map(|why| (part.into(), why)),
        }
    }

    /// Why a page cannot draw all of its patterns (DATA-36).
    fn notice(&self) -> Option<String> {
        let ((part, field), (other, why)) = (self.keeps.as_ref()?, self.served.as_ref()?);
        let (both, missing) = if part == other {
            (format!("and {why}"), "it is missing")
        } else {
            (
                format!("and `{other}` {why}"),
                "at least one of the two is missing",
            )
        };
        Some(format!(
            "`{part}` keeps the `PerSession` field `{field}`, {both}. A page that draws this cannot have both yet, so {missing}. Keep `{field}` in the page and pass its value to `{part}`. If a control of `{part}` changes it, also pass a handler of the page as a `Verb`.",
        ))
    }
}

/// Says which handlers of a drawn pattern cannot run (DATA-36).
fn part_notice(part: &str, drawn: &DrawnPart, target: &ExecutablePlan) -> Option<String> {
    let names: Vec<_> = (drawn.stored.iter())
        .filter(|field| {
            let mut handlers = target.handlers.values();
            handlers.any(|handler| field.used_by(handler, target))
        })
        .map(|field| format!("`{}`", field.name))
        .collect();
    let names = (!names.is_empty()).then(|| names.join(", "))?;
    Some(format!(
        "A page that draws `{part}` cannot run a handler that uses {names} yet. Its control does nothing, or the page shows \"This item is not available.\" in place of `{part}`. Keep the field and its control in the page, or pass a handler of the page to `{part}` as a `Verb` and give that to the control.",
    ))
}

/// Function IDs and block paths identify the same loop on each replay
/// of the outer walk. Only the IDs of assigned locals survive a replay.
type LoopAssignments = Map<(FunctionId, Vec<u32>), Set<LocalId>>;

/// The reads of a list item's row, and the reads that decide whether and where
/// the list has the row. The row's columns carry the labels of the latter.
struct ListItem {
    function: FunctionId,
    row: ValueId,
    reads: Trace,
    membership: Trace,
}

struct Lower<'a, 'b> {
    entry: bool,
    graph: Graph<'a, 'b>,
    applications: Map<(String, u32), Application>,
    positions: Vec<usize>,
    mounted: Set<SubPlanUseId>,
    /// The collections each pattern takes as inputs, by the pattern's path.
    collections: Rc<Map<String, Vec<schema::Row>>>,
    /// The record types of the rows that a handler writes out for them.
    first_rows: Map<TypeId, FirstRows>,
    pending: Map<SubPlanUseId, PendingUse>,
    instances: Map<(String, u32), Value>,
    projections: Map<(String, String), InputId>,
    arguments: Map<InputId, Trace>,
    providers: schema::Providers,
    plan: ExecutablePlan,
    lock: PlanLock,
    operations: Map<FunctionId, (String, String)>,
    /// The functions of `dates.ts` in use, by name and types of arguments.
    dates: Map<(String, Vec<TypeId>), temporal::SharedDate>,
    policy_inputs: Map<String, InputId>,
    state: Map<String, Slot>,
    names: Map<TypeId, Vec<String>>,
    variants: Map<TypeId, Vec<Ty>>,
    /// The types of matches, with the groups of their regular expressions.
    matches: Map<TypeId, Rc<[Group]>>,
    /// Whether each field of the `groups` of a match is always present.
    named_groups: Map<TypeId, Vec<bool>>,
    row_types: Map<Key, (TypeId, Fields)>,
    handlers: Map<(String, u32), HandlerId>,
    events: Map<HandlerId, Map<String, FieldId>>,
    event_names: Map<(InterfaceId, VerbId), Vec<String>>,
    member_records: Set<TypeId>,
    member_floors: Map<(InterfaceId, String), PolicyId>,
    member_handlers: Map<(InterfaceId, VerbId), HandlerId>,
    sinks: Vec<Sink>,
    guest_writes: Vec<Sink>,
    public_properties: Vec<flow::PublicProperty>,
    /// Reads that belong to some of the parts of a record or list, but not to all.
    partial_reads: Set<flow::ReadPlace>,
    /// The inputs that a pattern around this one binds.
    bound: Set<InputId>,
    /// Reads that are dynamic only because some paths do not make them.
    path_reads: Set<flow::ReadPlace>,
    /// Reads of a row's field that can lead to another row. The label of that
    /// row is known only at run time.
    reference_reads: Set<flow::ReadPlace>,
    /// The value of each child input, without the conditions around the child.
    passed: Map<InputId, Trace>,
    /// The list item that is being lowered.
    item: Option<ListItem>,
    private_texts: Vec<(TemplateId, HoleId, PrivateText)>,
    /// By the node of a reviewed control, the error if it sends a value that it
    /// does not disclose.
    undisclosed: Map<(TemplateId, u32), Error>,

    notices: Vec<Error>,
    /// Queries that only the rules of these requests run, although each can
    /// also hold other requests that these depend on.
    own_queries: Map<QueryId, Set<RuleId>>,
    active: Set<Key>,
    /// The call whose sign orders the elements of a sort.
    ordering: Option<(String, Span)>,
    loop_assignments: Option<LoopAssignments>,
    /// The function of each `return` lowered before the end of a pure function.
    /// Its value depends on what the earlier passes of a loop around it read.
    early_returns: Vec<FunctionId>,
    /// The type of the first `open` that `Lower::opened_type` found.
    opened: Option<TypeId>,
    /// The names that hold a copy of a stored collection's rows.
    copies: Set<Key>,
    sites: Map<(String, u32), String>,
    lists: Map<(String, u32), String>,
    projection: Option<view::ProjectionSnapshot>,
    request_parameters: Vec<Parameter>,
    request_inputs: Set<ViewInput>,
    tools: Set<HandlerId>,
    tool_signatures: Map<HandlerId, (Ty, Ty)>,
    tool_views: Map<String, (ViewId, Ty, Option<Key>)>,
    regions: Map<(String, u32), Vec<[String; 2]>>,
    extra_arms: Option<view::ExtraArms>,
    style_work: usize,
    share_work: usize,

    /// Whether the elements in progress are inside an `svg`.
    drawing: bool,
}

struct Slot {
    explicit_ref: bool,
    input: InputId,
    writable: Option<InputId>,
    relation: RelationId,
    field: Option<FieldId>,
}

/// A private field that a text control shows, with the error for a control
/// that always stays blank.
#[derive(Clone)]
struct PrivateText {
    row_type: TypeId,
    field: FieldId,
    /// Only an editor in the scope of one person or tab shows its field.
    personal: bool,
    error: Error,
}

/// The first text control that never shows its private field (CLIENT-62). The
/// arms of a conditional event hold the same control with different editors.
fn blank_control(
    controls: Vec<(TemplateId, HoleId, PrivateText)>,
    plan: &VerifiedPlan,
) -> Option<Error> {
    let mut shown = Map::<Error, bool>::new();
    for (template, hole, text) in controls {
        let edited = plan
            .text_editor(template, hole)
            .is_some_and(|editor| (editor.row_type, editor.field) == (text.row_type, text.field));
        *shown.entry(text.error).or_default() |= edited && text.personal;
    }
    shown
        .into_iter()
        .find_map(|(error, shown)| (!shown).then_some(error))
}

fn field_type(ty: TypeId) -> FieldType {
    FieldType {
        ty,
        optional: false,
        requires_integrity: None,
    }
}
// Keep unqualified names when replaying a lock that already assigned them.
fn export_path(lock: Option<&PlanLock>, path: &str, verb: bool) -> String {
    if lock.is_some_and(|l| l.exports.active.contains_key(path)) {
        path.into()
    } else if lock.is_some_and(|l| l.exports.active.contains_key(&format!("root-view:{path}"))) {
        format!("root-view:{path}")
    } else if verb {
        format!("verb:{path}")
    } else {
        format!("output:{path}")
    }
}

fn export(name: &str) -> ExportName {
    ExportName {
        current: name.into(),
        former: Default::default(),
    }
}

// Leave room for both lists and the flag syntax within a diagnostic frame.
fn edit_names(names: &[String]) -> String {
    let mut text = format!("{names:?}");
    if text.len() > 16_000 {
        text.truncate(text.floor_char_boundary(16_000));
        text.push('…');
    }
    text
}

fn work(scans: PlanKeys<RelationId>) -> WorkCounts {
    WorkCounts {
        rows_returned: false,
        changes_since_read: false,
        relations_scanned: scans,
        reference_hops: 0,
        other_spaces: 0,
        first_result_round_trips: 0,
    }
}

pub(crate) fn compile(
    graph: Graph<'_, '_>,
    types: Option<&mut crate::pattern_test::Interface>,
    owners: PatternHandlers,
    checked: &[crate::explanation::Handler],
) -> Result<Option<CompiledPlan>> {
    let file = graph.request.entry.clone();
    build(
        graph,
        types,
        owners,
        checked,
        #[cfg(test)]
        |_, _| {},
    )
    .map_err(|mut error| {
        if error.file.is_empty() {
            error.file = file
        }
        error
    })
}

pub(crate) fn build(
    mut graph: Graph<'_, '_>,
    types: Option<&mut crate::pattern_test::Interface>,
    owners: PatternHandlers,
    checked: &[crate::explanation::Handler],
    #[cfg(test)] mut inspect: impl FnMut(&ExecutablePlan, &[flow::Verdict]),
) -> Result<Option<CompiledPlan>> {
    let req = graph.request;
    let file = &req.entry;
    let error = |rule: &str, msg: String| Error::error(file, rule, msg);
    let reachable = lock::reachable(graph.analysis, file);
    if let Some((module, start)) = graph
        .facts
        .decorated_records
        .iter()
        .find(|(module, _)| reachable.contains(module.as_str()))
    {
        return Err(Error::at(
            module,
            &req.modules[module],
            *start as usize,
            "PLAN-50",
            "apply policies and scope to individual fields",
        ));
    }
    let mut decl = Declarations::default();
    let mut patterns = declarations(&mut graph, owners, &mut decl)?;
    if graph.facts.public_boundary {
        decl.policies.push("render:public".into());
    }
    if patterns.is_empty() {
        return Ok(None);
    }
    for pattern in patterns.values() {
        let mut fields = pattern.state.iter();
        let member = fields.find_map(|(name, field)| interface::unmatched(name, &field.ty));
        let state = (&pattern.body_file, &pattern.body, member);
        let events = pattern.handlers.iter().map(|((file, _), _, body, types)| {
            let member = interface::unmatched("", &types[0]);
            (file, body, member)
        });
        for (file, body, member) in std::iter::once(state).chain(events) {
            if let Some(member) = member {
                return Err(graph.error(
                    file,
                    body.params.span,
                    "PLAN-14",
                    format!(
                        "No instance can supply `{member}`, because it mixes record types. Declare \
                         one record type with a field that names the kind and optional fields for \
                         the rest, or one list or query for each record type."
                    ),
                ));
            }
        }
    }
    let selected = entry(&graph, &patterns)?;
    if let Some(types) = types {
        let root = &patterns[&selected];
        types.capture(&root.state, &root.output, &selected, &graph)?;
    }
    let sequence = order(&patterns, &selected)?;
    // Reserve the entry path in the existing export namespace. Preserve
    // unmarked UI exports on replay of an older version 1 lock.
    let ui = format!("{selected}.[UI]");
    let ordinary = format!("output:{ui}");
    if req.lock.as_ref().is_some_and(|l| {
        l.root_view_id().is_some() && !l.exports.active.contains_key(&format!("root-view:{ui}"))
    }) {
        return Err(error("PLAN-11", "lock names a different root view".into()));
    }
    if let Some(key) = decl.exports.iter_mut().find(|k| **k == ordinary)
        && !req
            .lock
            .as_ref()
            .is_some_and(|l| l.exports.active.contains_key(&ordinary))
    {
        *key = format!("root-view:{ui}");
    }
    // Keep the version 1 lock shape and preserve unmarked locks on replay.
    // Each reservation pairs a declaration path with a source field. Both
    // strings may contain punctuation, including the path separators.
    if !req.lock_mode.keeps_numbers()
        || req
            .lock
            .as_ref()
            .is_some_and(|lock| lock.exports.active.keys().any(|k| lock::interface_name(k)))
    {
        for (root, pattern) in &patterns {
            for (name, field) in &pattern.output {
                if let Ty::Verb(event) = &field.ty
                    && let Some(fields) = event.fields()
                {
                    let path = export_path(req.lock.as_ref(), &format!("{root}.{name}"), true);
                    for field in fields.keys() {
                        decl.exports
                            .push(format!("event:{}", serde_json::json!([path, field])));
                    }
                }
            }
        }
        for (name, field) in &patterns[&selected].state {
            if field.ty == Ty::Principal && !field.default && schema::wish(field).is_none() {
                let path = format!("input:{selected}.{name}");
                decl.exports
                    .push(format!("principal:{}", serde_json::json!([path, name])));
            }
        }
    }
    composition::storage(&mut patterns, &sequence, &mut decl, &graph)?;
    composition::output_policies(&graph, &patterns, &mut decl)?;
    if !graph.facts.guests.is_empty() {
        let clears: Vec<_> = decl
            .handlers
            .iter()
            .filter(|h| h.starts_with("presence:"))
            .map(|h| format!("clear-{h}"))
            .collect();
        decl.handlers.extend(clears);
    }
    let lineage = req.lineage(graph.analysis);
    for name in &mut decl.policies {
        if let Some(path) = name.strip_suffix(":Confidential") {
            *name = schema::policy_path(req.lock.as_ref(), path, "Confidential");
        } else if let Some(path) = name.strip_suffix(":pairedContract") {
            *name = schema::policy_path(req.lock.as_ref(), path, "pairedContract");
        }
    }
    let (lock, _) = req
        .lock_mode
        .reconcile(req.lock.as_ref(), &lineage, &decl, &req.edits)
        .map_err(|e| {
            let message = match e {
                lock::LockError::Changes(diff) => {
                    let numbered = req.lock.as_ref().is_some_and(PlanLock::numbers_sites);
                    format!(
                        "lock differs by {} additions, {} retirements and {} renames{}",
                        diff.added.len(),
                        diff.retired.len(),
                        diff.renamed.len(),
                        if numbered {
                            ". It numbers requests, children or other calls by their order. \
                             Update it once, so that it names them"
                        } else {
                            ""
                        }
                    )
                }
                lock::LockError::Ambiguous { section, missing, added } => format!(
                    "confirm renames or retirements in {section} (missing {}, added {}) with --rename {section}:<old>=<new> or --retire {section}:<name>{}",
                    edit_names(&missing),
                    edit_names(&added),
                    if section == "exports" && missing.iter().all(|name| lock::is_contract(name)) {
                        ". An `interface:` name stands for the fields that this pattern expects of \
                         another one. A type has several of them if it contains another such type"
                    } else {
                        ""
                    }
                ),
                lock::LockError::Invalid(reason) => reason,
            };
            error("PLAN-11", message)
        })?;
    let mut bytes = [0; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&lineage[2 * i..2 * i + 2], 16)
            .map_err(|_| error("PLAN-11", "invalid lineage".into()))?
    }
    let mut lock = lock;
    let mut implemented = Map::<String, Vec<Ty>>::new();
    for pattern in patterns.values() {
        for (key, app) in &pattern.applications {
            if let Some(contract) = &app.contract {
                implemented
                    .entry(app.target.clone())
                    .or_default()
                    .push(contract.clone());
            } else if let Some(contract) = graph.facts.instance_args.get(key) {
                implemented
                    .entry(app.target.clone())
                    .or_default()
                    .push(Ty::Instance(contract.clone().into()));
            }
        }
    }
    let mut reports = Map::new();
    for h in checked {
        if let Some(pattern) = &h.pattern {
            reports
                .entry(pattern)
                .or_insert_with(Map::new)
                .insert((h.at.file.as_str(), h.at.start), h);
        }
    }
    let collections = Rc::new(first_rows::collections(&patterns));
    let mut lowered = vec![];
    let mut inputs = Map::<InputId, Trace>::new();
    let mut passed = Map::<InputId, Trace>::new();
    let mut policies = Map::new();
    let mut providers = schema::Providers::default();
    let mut style_work = view::STYLE_WORK;
    let mut share_work = view::SHARE_WORK;
    for root in sequence.into_iter().rev() {
        let Pattern {
            origin,
            body_file,
            body,
            rows,
            handlers,
            sites,
            regions,
            lists,
            outputs,
            output,
            delegate,
            applications,
            ..
        } = patterns.remove(&root).unwrap();
        let mut l = Lower {
            entry: root == selected,
            graph,
            applications,
            positions: Vec::new(),
            mounted: Set::new(),
            collections: collections.clone(),
            first_rows: Map::new(),
            pending: Map::new(),
            instances: Map::new(),
            projections: Map::new(),
            arguments: Map::new(),
            providers,
            plan: emit::new_plan(LineageId(bytes)),
            lock,
            operations: Map::new(),
            dates: Map::new(),
            policy_inputs: Map::new(),
            state: Map::new(),
            names: Map::new(),
            variants: Map::new(),
            matches: Map::new(),
            named_groups: Map::new(),
            row_types: Map::new(),
            handlers: Map::new(),
            events: Map::new(),
            event_names: Map::new(),
            member_records: Set::new(),
            member_floors: Map::new(),
            member_handlers: Map::new(),
            sinks: vec![],
            guest_writes: vec![],
            public_properties: vec![],
            partial_reads: Set::new(),
            bound: inputs.keys().copied().collect(),
            path_reads: Set::new(),
            reference_reads: Set::new(),
            passed: Map::new(),
            item: None,
            private_texts: vec![],
            undisclosed: Map::new(),
            notices: vec![],
            own_queries: Map::new(),
            active: Set::new(),
            ordering: None,
            loop_assignments: None,
            early_returns: vec![],
            opened: None,
            copies: Set::new(),
            sites,
            regions,
            lists,
            extra_arms: None,
            projection: None,
            request_parameters: vec![],
            request_inputs: Set::new(),
            tools: Set::new(),
            tool_signatures: Map::new(),
            tool_views: Map::new(),
            style_work,
            share_work,
            drawing: false,
        };
        for (key, name, _, _) in &handlers {
            l.handlers
                .insert(key.clone(), HandlerId(l.lock.handlers.active[name]));
        }
        let declared = Span::new(origin.1, origin.1);
        l.schema(&root, rows)
            .map_err(|error| l.locate(&origin.0, declared, error))?;
        if let Some(attr) = l.graph.facts.record_policies.get(&origin).cloned() {
            if !handlers.is_empty() {
                return Err(error(
                    "PLAN-50",
                    "a writable record needs field and handler policies".into(),
                ));
            }
            let mut record = Field::new(Ty::Void);
            record.attributes.push(attr);
            let floor = l.policy(&root, &record, "Confidential")?;
            for relation in l.plan.relations.values_mut() {
                if relation.policies.existence.is_some() {
                    return Err(error(
                        "PLAN-50",
                        "conflicting record and collection policies".into(),
                    ));
                }
                relation.policies.existence = floor;
                relation.policies.declared_floor = floor;
                relation.policies.write_ceiling = floor;
            }
        }
        l.member_inputs(&root)?;
        let mut sources = Map::new();
        for (key, name, callback, ts) in handlers {
            l.graph.budget.charge(&key.0, 128 * (1 + l.state.len()))?;
            let id = HandlerId(l.lock.handlers.active[&name]);
            let start = l.sinks.len();
            let declared = Span::new(key.1, key.1);
            let branch = l
                .handler(&key, id, callback, &ts)
                .map_err(|error| l.locate(&key.0, declared, error))?;
            let handler = reports
                .get(&origin)
                .and_then(|handlers| handlers.get(&(key.0.as_str(), key.1)));
            if let Some(h) = handler {
                l.notices.extend(
                    h.diagnostics
                        .iter()
                        .filter(|d| d.severity == Severity::Notice)
                        .cloned(),
                );
            }
            let writes = &l.sinks[start..];
            if !writes.is_empty() {
                let report = handler.and_then(|h| h.body.as_ref().ok());
                let batch = flow::Batch::new(report, &branch, writes, &inputs, l.graph.budget)?;
                for sink in writes {
                    sources.insert(sink.site.function, batch);
                }
            }
            for (&symbol, names) in &l.graph.sources[key.0.as_str()].value_exports {
                if let [export] = names.as_slice()
                    && l.graph
                        .initializer(&(key.0.clone(), symbol))
                        .is_some_and(|expr| expr.span().start == key.1)
                {
                    l.operations.insert(
                        l.plan.handlers[&id].function,
                        (key.0.clone(), export.clone()),
                    );
                    break;
                }
            }
            if l.graph.facts.owner_handlers.contains(&key) {
                l.plan.interface.owner_handlers.insert(id);
            }
            if l.graph.facts.sender_handlers.contains(&key) {
                l.plan.interface.sender_handlers.insert(id);
            }
        }
        // The view reads the applications that are left.
        l.drop_used_applications();
        for captures in l.plan.interface.verb_captures.values() {
            for capture in captures.values() {
                l.plan.handlers.get_mut(&capture.handler).unwrap().bound = true;
            }
        }
        for (key, &handler) in &l.handlers.clone() {
            if let Some(attr) = l.graph.facts.record_policies.get(key).cloned() {
                let name = l
                    .lock
                    .handlers
                    .active
                    .iter()
                    .find(|(_, id)| **id == handler.0)
                    .unwrap()
                    .0
                    .clone();
                let mut record = Field::new(Ty::Void);
                record.attributes.push(attr);
                let policy = l.write_conditions(&name, &record, None, false)?;
                l.plan.interface.trusted_actions.insert(
                    handler,
                    policy
                        .ok_or_else(|| error("PLAN-50", "missing trusted event policy".into()))?,
                );
            }
        }
        l.outputs(&body_file, body, &root, outputs, &output, delegate)
            .map_err(|error| l.locate(&body_file, body.body.span, error))?;
        let named: Vec<_> = l.plan.bound_field_writers().collect();
        l.plan.interface.reviewed_writers.extend(named);
        l.link_issues()?;
        l.declare_window_indexes();
        l.plan.interface.never_relax = l.graph.facts.never_relax.contains(&origin);
        if l.graph.facts.listing_permissions.contains(&origin) {
            for (&view, out) in &l.plan.interface.outputs {
                if !out.fields.is_empty() {
                    l.plan.interface.listing_exports.insert(view);
                }
            }
        }
        for &handler in l.plan.interface.trusted_actions.keys() {
            l.plan.handlers[&handler].exported_verb.ok_or_else(|| {
                error(
                    "PLAN-50",
                    "a trusted event requires an exported verb".into(),
                )
            })?;
        }
        for (&view, def) in &l.plan.views {
            if let Some(template) = def.template
                && let Some(editors) = l.plan.interface.region_editors.remove(&template)
            {
                l.plan.interface.text_editors.insert(view, editors);
            }
        }
        for id in &l.tools {
            if l.plan.handlers[id].exported_verb.is_none() {
                return Err(error(
                    "EFFECT-43",
                    "export each dialog tool as a verb".into(),
                ));
            }
        }
        for contract in implemented.remove(&root).unwrap_or_default() {
            l.provide(&root, &contract)?;
        }
        // A title projection can share an application with the child view.
        l.drop_used_applications();
        if let Some(((file, start), _)) = l.applications.first_key_value() {
            return Err(l.graph.error(
                file,
                Span::new(*start, *start),
                "PLAN-61",
                "mount the child view at its application site",
            ));
        }
        l.bind_operations()?;
        l.name_arguments(&root)?;
        policies.extend(l.plan.policies.clone());
        // A field setter has no instruction of its own in the view's SSA.
        // Check its flow separately from the debug entries keyed by instruction.
        flow::check(
            &policies,
            l.guest_writes,
            true,
            &inputs,
            &Map::new(),
            l.graph.budget,
        )?;
        flow::check_public(
            &policies,
            l.public_properties,
            &l.partial_reads,
            &passed,
            l.graph.budget,
        )?;
        let flows = flow::check(&policies, l.sinks, false, &inputs, &sources, l.graph.budget)?;
        for (&ty, names) in &l.names {
            if let TypeDef::Record { fields } = &l.plan.types[ty.0 as usize]
                && fields.len() == names.len()
                && !l.member_records.contains(&ty)
            {
                l.graph.budget.charge(&root, names.len() * 8)?;
                l.plan.interface.record_names.insert(
                    ty,
                    names.iter().map(|name| Text::from(name.as_str())).collect(),
                );
            }
        }
        #[cfg(test)]
        inspect(&l.plan, &flows);
        for (id, mut trace) in l.arguments {
            flow::expand(&mut trace, &inputs, l.graph.budget)?;
            inputs.entry(id).or_default().extend(trace);
        }
        for (id, trace) in l.passed {
            let trace = flow::whole(trace, &l.partial_reads, &passed, l.graph.budget)?;
            passed.entry(id).or_default().extend(trace);
        }
        graph = l.graph;
        lock = l.lock;
        providers = l.providers;
        style_work = l.style_work;
        share_work = l.share_work;
        l.notices.sort();
        l.notices.dedup();
        let controls = (l.private_texts, l.undisclosed);
        lowered.push((root, l.plan, l.pending, flows, l.notices, controls));
    }

    let mut links = vec![];
    let mut installed = Map::<String, InstalledPlan>::new();
    let mut parts = Map::<String, Parts>::new();
    let mut primary = None;
    for (root, mut plan, pending, flows, mut diagnostics, controls) in lowered.into_iter().rev() {
        let (private_texts, mut undisclosed) = controls;
        let mut targets = Set::new();
        let mut drawn = Parts::default();
        let mut keeper = None;
        // Whether one of the drawn patterns already has the notice.
        let mut told = false;
        for (id, child) in pending {
            let target = installed[&child.target].verified();
            if let Some(element) = &child.element
                && target
                    .rules
                    .keys()
                    .any(|&rule| target.reply(rule).is_some())
            {
                return Err(graph.error(
                    &element.file,
                    element.span,
                    "LANG-65",
                    "this pattern makes a request, which is not sent for an element of another pattern's view. Make the request in the outer pattern, inside the map for a list, and pass its answer as an input",
                ));
            }
            if let Some(element) = &child.element {
                let notice = |message| {
                    let mut notice = graph.error(&element.file, element.span, PART_STATE, message);
                    notice.severity = Severity::Notice;
                    notice
                };
                let part = child.target.rsplit(['#', '/']).next().unwrap_or_default();
                diagnostics.extend(part_notice(part, element, target.executable()).map(notice));
                let plan = target.executable();
                let inner = &parts[&child.target];
                told |= inner.notice().is_some();
                for found in [&Parts::of(part, element, plan), inner] {
                    if drawn.keeps.is_none() && found.keeps.is_some() {
                        drawn.keeps.clone_from(&found.keeps);
                        keeper = Some((element.file.clone(), element.span));
                    }
                    if drawn.served.is_none() {
                        drawn.served.clone_from(&found.served);
                    }
                }
            }
            let hash = target.hash();
            targets.insert(child.target);
            plan.sub_plans.insert(
                id,
                SubPlanUse {
                    site: child.site,
                    target: SubPlanTarget::Plan { hash },
                    mode: child.mode,
                    bindings: child.bindings,
                },
            );
        }
        if !told
            && let Some((file, span)) = keeper
            && let Some(message) = drawn.notice()
        {
            let mut notice = graph.error(&file, span, PART_STATE, message);
            notice.severity = Severity::Notice;
            diagnostics.push(notice);
        }
        parts.insert(root.clone(), drawn);
        diagnostics.sort();
        diagnostics.dedup();
        let imports = targets
            .iter()
            .map(|name| &installed[name])
            .collect::<Vec<_>>();
        // The browser resolves a child's policy from the parent's evidence
        // only when the policy ID and definition both match. Include each
        // child's principal-only floor under its own stable ID.
        let viewer = schema::viewer_policy();
        for child in &imports {
            let verified = child.verified();
            let policies = &verified.executable().policies;
            graph
                .budget
                .charge(&graph.request.entry, 64 * policies.len())?;
            for (&id, policy) in policies {
                if policy == &viewer {
                    plan.policies.entry(id).or_insert_with(|| viewer.clone());
                }
            }
        }
        for query in plan.queries.values_mut() {
            query.viewer_dependent |= query.inputs.iter().any(|dependency| {
                let ViewInput::Binding { input } = dependency else {
                    return false;
                };
                plan.inputs[input]
                    .wish
                    .as_ref()
                    .is_some_and(|wish| wish.source == WishSource::Home)
            });
        }
        let debug = flow::debug(&plan, &flows, &diagnostics);
        let (artifact, debug_frame, blank) = emit::with_debug(plan, debug, &imports, |verified| {
            blank_control(private_texts, verified)
        })
        .map_err(|e| match e {
            emit::EmitError::Invalid(PlanRejection::UndisclosedArgument(template, node))
                if let Some(error) = undisclosed.remove(&(template, node)) =>
            {
                error
            }
            _ => error("PLAN-7", format!("invalid executable: {e:?}")),
        })?;
        if let Some(blank) = blank {
            return Err(blank);
        }
        let result = LinkedPlan {
            root: root.clone(),
            plan_bytes: artifact.bytes,
            debug_frame,
            plan_hash: artifact.hash.0,
            diagnostics,
            flows,
        };
        if root == selected {
            primary = Some(result);
        } else {
            let child =
                InstalledPlan::install_with_imports(&result.plan_bytes, artifact.hash, &imports)
                    .map_err(|e| error("PLAN-7", format!("invalid library plan: {e:?}")))?;
            installed.insert(root, child);
            links.push(result);
        }
    }
    let primary = primary.unwrap();
    if req.lock_mode == crate::LockMode::NameSites {
        lock.rename_sites(&decl.renames);
    }
    Ok(Some(CompiledPlan {
        root: primary.root,
        plan_bytes: primary.plan_bytes,
        debug_frame: primary.debug_frame,
        plan_hash: primary.plan_hash,
        updated_lock: lock,
        diagnostics: primary.diagnostics,
        flows: primary.flows,
        links,
    }))
}

impl Lower<'_, '_> {
    fn plan_error(&self, file: &str, span: Span, message: impl Into<String>) -> Error {
        self.graph.error(file, span, "PLAN-61", message)
    }

    /// Attaches the innermost source location to failures from plan-only helpers.
    fn locate(&self, file: &str, span: Span, error: Error) -> Error {
        if (error.line, error.column) == (1, 1)
            && matches!(error.rule.as_str(), "PLAN-61" | "PLAN-14" | "PLAN-50")
            && (error.file.is_empty() || error.file == file)
        {
            self.graph.error(file, span, &error.rule, error.message)
        } else {
            error
        }
    }

    /// States the names of the arguments of each verb that the plan exports,
    /// requires or provides (XSPACE-38).
    fn name_arguments(&mut self, root: &str) -> Result<()> {
        let interface = &mut self.plan.interface;
        for (&verb, export) in &interface.verbs {
            let Some(arguments) = self.events.get(&export.handler).filter(|a| !a.is_empty()) else {
                continue;
            };
            self.graph.budget.charge(root, arguments.len() * 8)?;
            let mut names: Vec<_> = arguments.iter().map(|(name, id)| (id, name)).collect();
            names.sort();
            let names = names.iter().map(|(_, name)| Text::from(name.as_str()));
            interface.verb_arguments.insert(verb, names.collect());
        }
        for (&(id, verb), names) in &self.event_names {
            let declared = [&interface.requires, &interface.provides]
                .into_iter()
                .filter_map(|contracts| contracts.get(&id))
                .any(|contract| contract.verbs.contains_key(&verb));
            if declared && !names.is_empty() {
                self.graph.budget.charge(root, names.len() * 8)?;
                let names = names.iter().map(|name| Text::from(name.as_str()));
                interface
                    .member_arguments
                    .entry(id)
                    .or_default()
                    .insert(verb, names.collect());
            }
        }
        Ok(())
    }

    fn ty(&mut self, t: TypeDef) -> TypeId {
        if let Some(i) = self.plan.types.iter().position(|x| *x == t) {
            return TypeId(i as u32);
        }
        let id = TypeId(self.plan.types.len() as u32);
        self.plan.types.push(t);
        id
    }

    fn constant(&mut self, ty: TypeId, value: Literal) -> ConstantId {
        self.intern_constant(Constant::Value { ty, value })
    }

    fn intern_constant(&mut self, c: Constant) -> ConstantId {
        if let Some(i) = self.plan.constants.iter().position(|x| *x == c) {
            return ConstantId(i as u32);
        }
        let id = ConstantId(self.plan.constants.len() as u32);
        self.plan.constants.push(c);
        id
    }

    fn notice(&mut self, file: &str, span: Span, rule: &str, message: &str) {
        let mut d = self.graph.error(file, span, rule, message);
        d.severity = Severity::Notice;
        self.notices.push(d);
    }
}
mod search;
