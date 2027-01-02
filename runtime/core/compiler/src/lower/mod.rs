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
mod shared_indexes;
mod sites;
mod temporal;
mod text;
mod view;
use crate::LinkedPlan;
use crate::types::matches::Group;
use commonfabric_core_verify::{InstalledPlan, PlanRejection, VerifiedPlan};
use composition::{Application, Pattern, declarations, entry, order};
use first_rows::{Columns, FirstRows};
use function::{Binding, Captures, Frame, Value};

// Input flows travel from callers to children. Hashes become available
// in the other direction, after the child passes verification.
#[derive(Clone)]
struct PendingUse {
    site: SiteId,
    target: String,
    bindings: Map<InputId, commonfabric_core_ir::plan::Binding>,
    mode: SubPlanMode,
    /// Where the pattern is written as an element of a view.
    element: Option<(String, Span)>,
    stored: Vec<StoredField>,
}

/// A field of a drawn pattern that a handler of it cannot use yet.
#[derive(Clone)]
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

/// Says which handlers of a drawn pattern cannot run (DATA-36).
fn part_notice(child: &PendingUse, target: &ExecutablePlan) -> Option<String> {
    let names: Vec<_> = (child.stored.iter())
        .filter(|field| {
            let mut handlers = target.handlers.values();
            handlers.any(|handler| field.used_by(handler, target))
        })
        .map(|field| format!("`{}`", field.name))
        .collect();
    let part = child.target.rsplit(['#', '/']).next()?;
    let names = (!names.is_empty()).then(|| names.join(", "))?;
    Some(format!(
        "A page that draws `{part}` cannot run a handler that uses {names} yet. Its control does nothing, or the page shows \"This page does not exist, or you cannot open it.\" in place of `{part}`. Keep the field and its control in the page, or pass a handler of the page to `{part}` as a `Verb` and give that to the control.",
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
    /// The lists of instances that can be absent, by the names of the state
    /// field and of the list. Only a query reads them.
    optional_lists: Map<(String, String), InputId>,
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
    /// The fields that a spread left out of a record type that does not name
    /// them. JavaScript keeps them.
    dropped: Set<(TypeId, String)>,
    /// The record types into which values of a record type were copied. What one
    /// has lost, the other lacks too.
    copied_into: Map<TypeId, Set<TypeId>>,
    /// The optional fields that a conversion took to be absent from a record type
    /// that does not name them.
    filled: Set<(TypeId, String)>,
    /// Whether the copies that are made now go to `JSON.stringify`, so that
    /// nothing reads a field of them.
    unread: bool,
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
    /// Elements for public data that are computed after other values.
    late: Vec<flow::Late>,
    /// What decides that the JSX being lowered is drawn: the reads of each list
    /// and each condition around it.
    around: Vec<Trace>,
    /// The elements so far that hand out that they are there: file, name, place.
    placed: Vec<(String, String, Span)>,
    /// Reads that belong to some of the parts of a record or list, but not to all.
    partial_reads: Set<flow::ReadPlace>,
    /// The inputs that a pattern around this one binds.
    bound: Set<InputId>,
    /// Parents are lowered first. A press on a verb input can be local
    /// only when every mount passes a predictable handler directly.
    local_verbs: Map<InputId, bool>,
    /// Reads that are dynamic and still public by their declaration: some paths do
    /// not make them, or they give the viewer's name, whose label only proves it.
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
    /// The functions with a `return` before their last statement.
    returned: Set<FunctionId>,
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
    if let Some(((module, start), policy)) = graph
        .facts
        .decorated_records
        .iter()
        .find(|((module, _), _)| reachable.contains(module.as_str()))
    {
        return Err(Error::at(
            module,
            &req.modules[module],
            *start as usize,
            "PLAN-50",
            crate::advice::unsupported(policy, "the whole record"),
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
                    "confirm renames or retirements in {section} (missing {}, added {}) with --rename {section}:<old>=<new> or --retire {section}:<name>",
                    edit_names(&missing), edit_names(&added)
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
    let mut local_verbs = Map::new();
    let mut policies = Map::new();
    let mut providers = schema::Providers::default();
    let mut drawn = Set::new();
    let mut writers = Map::new();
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
            optional_lists: Map::new(),
            arguments: Map::new(),
            providers,
            plan: emit::new_plan(LineageId(bytes)),
            lock,
            operations: Map::new(),
            dates: Map::new(),
            policy_inputs: Map::new(),
            state: Map::new(),
            names: Map::new(),
            dropped: Set::new(),
            copied_into: Map::new(),
            filled: Set::new(),
            unread: false,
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
            late: vec![],
            around: vec![],
            placed: vec![],
            partial_reads: Set::new(),
            bound: inputs.keys().copied().collect(),
            local_verbs,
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
            returned: Set::new(),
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
        l.schema(&root, rows, &origin.0, declared)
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
            if drawn.contains(&root)
                && let Some(error) = writes
                    .iter()
                    .find_map(|sink| l.foreign_write(id, sink, &writers))
            {
                return Err(error);
            }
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
        // A title can share an application with the child view, and several
        // uses of a library share one.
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
        for child in l.pending.values().filter(|child| child.element.is_some()) {
            drawn.insert(child.target.clone());
        }
        // A page is lowered before its children. Keep its writer names for
        // diagnostics even when a child has no local writer for the field.
        for (&id, policy) in &l.plan.policies {
            if let Some(condition) = &policy.authorized_writers {
                let atoms = condition.clauses.iter().flat_map(|c| &c.alternatives);
                let handlers = atoms.filter_map(PolicyAtom::writer).map(|(id, _)| id);
                writers.entry(id).or_insert_with(|| handlers.collect());
            }
        }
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
        let late =
            flow::late_elements(&policies, l.late, &l.partial_reads, &passed, l.graph.budget)?;
        l.notices.extend(late);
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
        local_verbs = l.local_verbs;
        style_work = l.style_work;
        share_work = l.share_work;
        l.notices.sort();
        l.notices.dedup();
        let controls = (l.private_texts, l.undisclosed);
        lowered.push((root, l.plan, l.pending, flows, l.notices, controls, origin));
    }
    // The plan of a parent holds its child's hash. Settle the indexes of every
    // plan before the first one is hashed.
    let mut plans: Vec<_> = lowered
        .iter_mut()
        .map(|(root, plan, ..)| (&*root, plan))
        .collect();
    plans.sort_by_key(|(root, _)| **root != selected);
    let mut plans: Vec<_> = plans.into_iter().map(|(_, plan)| plan).collect();
    shared_indexes::share(&mut plans, &selected, graph.budget)?;

    let mut links = vec![];
    let mut installed = Map::<String, InstalledPlan>::new();
    let mut primary = None;
    for (root, mut plan, pending, flows, mut diagnostics, controls, origin) in
        lowered.into_iter().rev()
    {
        let (private_texts, mut undisclosed) = controls;
        let mut targets = Set::new();
        for (id, child) in pending {
            let target = installed[&child.target].verified();
            if let Some((file, span)) = &child.element
                && target
                    .rules
                    .keys()
                    .any(|&rule| target.response_field(rule).is_some())
            {
                return Err(graph.error(
                    file,
                    *span,
                    "LANG-65",
                    "this pattern makes a request, which is not sent for an element of another pattern's view. Make the request in the outer pattern, inside the map for a list, and pass its answer as an input",
                ));
            }
            if let Some((file, span)) = &child.element
                && let Some(message) = part_notice(&child, target.executable())
            {
                let mut notice = graph.error(file, *span, PART_STATE, message);
                notice.severity = Severity::Notice;
                diagnostics.push(notice);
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
        let undeclared = view::undeclared_control(&plan);
        let (artifact, debug_frame, blank) = emit::with_debug(plan, debug, &imports, |verified| {
            blank_control(private_texts, verified)
        })
        .map_err(|e| match (e, undeclared) {
            (emit::EmitError::Invalid(PlanRejection::UndisclosedArgument(template, node)), _)
                if let Some(error) = undisclosed.remove(&(template, node)) =>
            {
                error
            }
            (
                emit::EmitError::Invalid(PlanRejection::InvalidEventBinding),
                Some((site, message)),
            ) => match undisclosed.remove(&site) {
                Some(control) => Error { message, ..control },
                None => error("LANG-122", message),
            },
            (emit::EmitError::Encoding(e), _) => error(
                "PLAN-7",
                format!("Cannot encode the plan for {root} ({e:?})"),
            ),
            (emit::EmitError::Invalid(e), _) => graph.error(
                &origin.0,
                Span::new(origin.1, origin.1),
                "PLAN-7",
                crate::advice::invalid(&root, e),
            ),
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
