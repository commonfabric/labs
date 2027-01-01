//! The public interface is a projection of the installed declarations.

mod delivery;

mod space;
use crate::{plans::verified::Declared, resolve::SessionIds};
use commonfabric_core_abi::describe::{
    Callable, Describe, Described, Export, ExportKind, Field, Type,
};
use commonfabric_core_exec::roles::Role;
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::events::PrincipalId;
use commonfabric_core_verify::{Operand, upgrade::Arguments};
pub(crate) use delivery::Delivery;
pub use space::{ROW, ReferencedRow};
pub(crate) use space::{clearance, clearance_at, visible_in};

fn name(text: &Text) -> Option<String> {
    String::from_utf16(&text.to_utf16()).ok()
}

fn label(expr: &LabelExpr) -> String {
    match expr {
        LabelExpr::Declared { policy } => format!("policy({})", policy.0),
        LabelExpr::Param { parameter } => format!("parameter({})", parameter.0),
        LabelExpr::Field { field } => format!("field({},{})", field.relation.0, field.field.0),
        LabelExpr::Existence { relation } => format!("existence({})", relation.0),
        LabelExpr::Context { value } => format!("context({value:?})"),
        LabelExpr::Join { terms } => format!(
            "join({})",
            terms.iter().map(label).collect::<Vec<_>>().join(",")
        ),
        LabelExpr::Dynamic => "dynamic".into(),
    }
}

/// A delegated description shares one frame. Count the length prefix and
/// UTF-16 units the protocol writes for each repeated name.
pub(crate) struct Names {
    remaining: usize,
    records: bool,
    expanded: bool,
    retry: bool,
}

impl Default for Names {
    fn default() -> Self {
        Self {
            remaining: commonfabric_core_protocol::MAX_FRAME_BYTES,
            records: true,
            expanded: false,
            retry: false,
        }
    }
}

impl Names {
    pub(crate) fn numeric() -> Self {
        Self {
            records: false,
            ..Default::default()
        }
    }

    fn take(&mut self, text: &Text) -> Option<String> {
        self.expanded = true;
        let value = bounded_name(text, &mut self.remaining);
        // An unavailable delegate can otherwise look like the end of the path.
        self.retry |= value.is_none();
        value
    }

    // Rebuild uniformly using numeric record fields if expanding names
    // would lose a previously encodable interface. Keep enum literals.
    fn project<T>(mut build: impl FnMut(&mut Self) -> Option<T>) -> Option<T> {
        let mut names = Self::default();
        let result = build(&mut names);
        if names.retry || (names.expanded && result.is_none()) {
            return build(&mut Self::numeric());
        }
        result
    }
}

fn bounded_name(text: &Text, remaining: &mut usize) -> Option<String> {
    let units = text.to_utf16();
    let bytes = size_of::<u32>() + size_of_val(units.as_slice());
    *remaining = remaining.checked_sub(bytes)?;
    String::from_utf16(&units).ok()
}

struct Schema<'a> {
    plan: &'a ExecutablePlan,
    remaining: usize,
    // Enum cases are mandatory, even with numeric record fields. Bound
    // each plan separately because wrappers can shadow entire exports.
    enum_bytes: usize,
    names: &'a mut Names,
}

impl<'a> Schema<'a> {
    fn new(plan: &'a ExecutablePlan, names: &'a mut Names) -> Self {
        Self {
            plan,
            remaining: 65536,
            enum_bytes: commonfabric_core_protocol::MAX_FRAME_BYTES,
            names,
        }
    }

    fn field(&mut self, id: u32, ty: &FieldType, depth: usize) -> Option<Field> {
        Some(Field {
            id,
            name: id.to_string(),
            optional: ty.optional,
            label: "dynamic".into(),
            ty: self.ty(ty.ty, depth)?,
        })
    }

    /// Bounds expansion of shared type subgraphs. Row references terminate
    /// recursion at the referenced type's identity.
    fn ty(&mut self, id: TypeId, depth: usize) -> Option<Type> {
        self.remaining = self.remaining.checked_sub(1)?;
        if depth >= 32 {
            return None;
        }
        let next = depth + 1;
        Some(match self.plan.types.get(id.0 as usize)? {
            TypeDef::Row { fields } => Type::Record(
                fields
                    .iter()
                    .map(|(i, f)| self.field(i.0, f, next))
                    .collect::<Option<_>>()?,
            ),
            TypeDef::Record { fields } => Type::Record(
                fields
                    .iter()
                    .map(|(i, f)| {
                        let mut field = self.field(*i, f, next)?;
                        if self.names.records
                            && let Some(names) = self.plan.interface.record_names.get(&id)
                        {
                            field.name = self.names.take(names.get(*i as usize)?)?;
                        }
                        Some(field)
                    })
                    .collect::<Option<_>>()?,
            ),
            TypeDef::Union { cases } => Type::Union(
                cases
                    .iter()
                    .map(|(&id, &t)| {
                        Some(Field {
                            id,
                            name: id.to_string(),
                            optional: false,
                            label: "dynamic".into(),
                            ty: self.ty(t, next)?,
                        })
                    })
                    .collect::<Option<_>>()?,
            ),
            TypeDef::Enum { cases } => Type::Union(
                cases
                    .iter()
                    .map(|(&id, n)| {
                        self.remaining = self.remaining.checked_sub(1)?;
                        Some(Field {
                            id,
                            name: bounded_name(n, &mut self.enum_bytes)?,
                            optional: false,
                            label: "dynamic".into(),
                            ty: Type::Scalar("unit".into()),
                        })
                    })
                    .collect::<Option<_>>()?,
            ),
            TypeDef::Array { element } | TypeDef::Set { element } => {
                Type::Array(Box::new(self.ty(*element, next)?))
            }
            TypeDef::Optional { value } => Type::Optional(Box::new(self.ty(*value, next)?)),
            TypeDef::Reference {
                kind: RefKind::Instance { interface },
            } => Type::Instance(interface.0),
            TypeDef::Reference { kind } => Type::Reference(match kind {
                RefKind::RowRef { row_type }
                | RefKind::FieldRef { row_type, .. }
                | RefKind::Writable { row_type, .. }
                | RefKind::Output { row_type }
                | RefKind::Collection { row_type } => row_type.0,
                RefKind::Query { signature } | RefKind::Verb { signature } => signature.0,
                RefKind::PerRowRef { owner, .. } => owner.0,
                _ => id.0,
            }),
            TypeDef::Decimal { scale } => Type::Scalar(format!("decimal({scale})")),
            TypeDef::Vector { .. } => Type::Scalar("vector".into()),
            TypeDef::Available { value } => Type::Union(vec![
                Field {
                    id: 0,
                    name: "available".into(),
                    optional: false,
                    label: "dynamic".into(),
                    ty: self.ty(*value, next)?,
                },
                Field {
                    id: 1,
                    name: "unavailable".into(),
                    optional: false,
                    label: "dynamic".into(),
                    ty: Type::Scalar("unavailableReason".into()),
                },
            ]),
            TypeDef::Map { key, value } => Type::Array(Box::new(Type::Record(vec![
                Field {
                    id: 0,
                    name: "key".into(),
                    optional: false,
                    label: "dynamic".into(),
                    ty: self.ty(*key, next + 1)?,
                },
                Field {
                    id: 1,
                    name: "value".into(),
                    optional: false,
                    label: "dynamic".into(),
                    ty: self.ty(*value, next + 1)?,
                },
            ]))),
            TypeDef::Signature { .. } => return None,
            scalar => Type::Scalar(format!("{scalar:?}").to_ascii_lowercase()),
        })
    }

    fn rows(&mut self, ty: TypeId, q: QueryId, output: Option<&ExportOutput>) -> Option<Type> {
        let Type::Record(mut fields) = self.ty(ty, 0)? else {
            return None;
        };
        let query = self.plan.queries.get(&q)?;
        if let Some(out) = output {
            fields.retain(|f| out.fields.values().any(|ex| ex.field.0 == f.id));
        }
        for field in &mut fields {
            if let Some(out) = output {
                let ex = out.fields.values().find(|ex| ex.field.0 == field.id)?;
                field.name = name(&ex.name.current)?;
            }
            let target = LabelTarget::OperatorColumn {
                query: q,
                node: query.output.node,
                field: FieldId(field.id),
            };
            if let Some(expr) = self
                .plan
                .labels
                .get(&target)
                .or_else(|| output.map(|o| &o.label))
            {
                field.label = label(expr);
            }
        }
        Some(Type::Record(fields))
    }
}

fn work(plan: &ExecutablePlan, q: QueryId) -> Option<WorkCounts> {
    let query = plan.queries.get(&q)?;
    Some(WorkCounts {
        rows_returned: true,
        changes_since_read: false,
        relations_scanned: query
            .nodes
            .iter()
            .filter_map(|n| match n.operator {
                Operator::Scan { relation } => Some(relation),
                _ => None,
            })
            .collect(),
        reference_hops: query
            .nodes
            .iter()
            .filter(|n| matches!(n.operator, Operator::Lookup { .. }))
            .count() as u32,
        other_spaces: 0,
        first_result_round_trips: 1,
    })
}

/// The handlers that can reach an outside effect, including through a
/// cycle. A target chosen at run time can call a verb with such an effect.
fn outside(plan: &ExecutablePlan) -> std::collections::BTreeSet<HandlerId> {
    let mut callers = std::collections::BTreeMap::<_, Vec<_>>::new();
    let mut pending = Vec::new();
    for (&id, handler) in &plan.handlers {
        if !handler.effects.effects.is_empty() {
            pending.push(id);
        }
        for target in &handler.effects.sends {
            match *target {
                EventTarget::Handler { handler } => callers.entry(handler).or_default().push(id),
                EventTarget::Space {
                    action: SpaceAction::Leave | SpaceAction::Take | SpaceAction::Delete,
                } => {}
                EventTarget::Space {
                    action:
                        SpaceAction::GiveReader | SpaceAction::GiveWriter | SpaceAction::GiveOwner,
                }
                | EventTarget::Member { .. }
                | EventTarget::VerbParameter { .. } => pending.push(id),
            }
        }
    }
    let mut reached = std::collections::BTreeSet::new();
    while let Some(id) = pending.pop() {
        if reached.insert(id)
            && let Some(next) = callers.remove(&id)
        {
            pending.extend(next);
        }
    }
    reached
}

fn effects(summary: &EffectSummary, outside: bool) -> Vec<String> {
    let mut result = Vec::new();
    if summary.reads != ReadSummary::default() {
        result.push("read".into());
    }
    for (effect, present) in [
        (
            "write",
            !summary.writes.is_empty() || !summary.writes_through_parameters.is_empty(),
        ),
        (
            "create",
            !summary.creates.is_empty() || !summary.creates_instances.is_empty(),
        ),
        ("remove", !summary.removes.is_empty()),
        (
            if outside { "send" } else { "send-internal" },
            !summary.sends.is_empty(),
        ),
    ] {
        if present {
            result.push(effect.into());
        }
    }
    result.extend(summary.effects.iter().map(|e| format!("effect({})", e.0)));
    result
}

/// Build and finish the complete description under one name budget.
/// Finishing includes any frame overhead beyond the field names.
pub(crate) fn describe_path<T>(
    store: &commonfabric_core_store::binding::Store,
    request: &Describe,
    reader: &crate::resolve::PathReader,
    mut describe: impl FnMut(&Describe, &mut Names) -> Option<(Declared, Described)>,
    mut finish: impl FnMut(Described) -> Option<T>,
) -> Option<T> {
    Names::project(|names| {
        let description = assemble(store, request, reader, |m| describe(m, names))?;
        if names.retry {
            return None;
        }
        finish(description)
    })
}

/// Merges the public declarations of authenticated providers. Mask names from
/// the plan before filtering by role so a withheld verb still shadows its peer.
/// A provider behind an input that the reader may not read is left out, as one
/// that is not there.
fn assemble(
    store: &commonfabric_core_store::binding::Store,
    request: &Describe,
    reader: &crate::resolve::PathReader,
    mut describe: impl FnMut(&Describe) -> Option<(Declared, Described)>,
) -> Option<Described> {
    use commonfabric_core_abi::describe::ExportOrigin;
    let mut current = request.clone();
    let (mut plan, mut result) = describe(&current)?;
    if plan.interface.delegate.is_none() {
        return Some(result);
    }
    let mut path = crate::resolve::ExportPath::new(reader);
    let mut origins = std::collections::BTreeMap::new();
    let mut reserved = std::collections::BTreeSet::new();
    let mut hash = result.plan_hash;
    while plan.interface.delegate.is_some() {
        let reservations = crate::resolve::lock::retained(store, hash, plan.header.lineage).ok()?;
        let next = path.next(store, current.instance, hash, &plan);
        let Some(instance) = next.ok()? else {
            break;
        };
        crate::resolve::lock::names(&plan, &reservations, |name, _, _, _| {
            reserved.insert(name.to_owned());
            Ok(())
        })
        .ok()?;
        current.instance = instance;
        let Some((provider, description)) = describe(&current) else {
            break;
        };
        hash = description.plan_hash;
        let origin = ExportOrigin {
            instance,
            lineage: description.lineage,
            plan_hash: hash,
        };
        for export in description.exports {
            if reserved.contains(&export.name) {
                continue;
            }
            origins.insert(export.name.clone(), origin);
            result.exports.push(export);
        }
        plan = provider;
    }
    result.origins = Some(origins);
    Some(result)
}

/// Public outputs and the entry view can be mounted directly. An internal
/// template slot has no independent read capability.
pub(crate) fn view(plan: &ExecutablePlan, id: u32) -> Option<ViewId> {
    if let Some(query) = plan.interface.queries.get(&ExportQueryId(id)) {
        return plan
            .views
            .iter()
            .find(|(_, v)| v.query == query.query && v.row_type == query.row_type)
            .map(|(&id, _)| id);
    }
    let view = ViewId(id);
    (plan.interface.outputs.contains_key(&view) || crate::http::presentation(plan, view))
        .then_some(view)
}

/// Projects an authorized installation. The caller checks session identifiers,
/// plan delivery and existence before handing off the role and immutable plan.
pub(crate) fn describe_plan(
    request: &Describe,
    access: Role,
    hash: PlanHash,
    plan: &ExecutablePlan,
    lock: Option<&[u8]>,
    names: &mut Names,
) -> Option<Described> {
    let mut schema = Schema::new(plan, names);
    let caller = |schema: &mut Schema, parameters: &[Parameter]| {
        parameters
            .iter()
            .filter(|p| p.source == ParameterSource::Caller)
            .map(|p| {
                Some(Field {
                    id: p.id.0,
                    name: p.id.0.to_string(),
                    optional: false,
                    label: "dynamic".into(),
                    ty: schema.ty(p.ty, 0)?,
                })
            })
            .collect::<Option<_>>()
    };
    let mut exports = Vec::new();
    let interface = &plan.interface;
    if access.can_read() {
        for (&id, out) in &interface.outputs {
            let q = plan.views.get(&id)?.query;
            exports.push(Export {
                id: id.0,
                name: name(&out.name.current)?,
                kind: if out.kind() == OutputKind::Title {
                    ExportKind::Title
                } else {
                    ExportKind::Output
                },
                description: None,
                parameters: caller(&mut schema, &plan.queries[&q].parameters)?,
                rows: Some(schema.rows(out.row_type, q, Some(out))?),
                event: None,
                result: None,
                needs_person: false,
                callable: None,
                effects: vec!["read".into()],
                requirements: vec![],
                work: work(plan, q)?,
            });
        }
        let default_view = crate::http::root_view(plan)
            .filter(|id| {
                !interface.outputs.contains_key(id)
                    && !interface.queries.contains_key(&ExportQueryId(id.0))
            })
            .map(|id| (id, "[UI]"));
        for (id, key) in default_view.into_iter().chain(
            interface
                .presentations
                .iter()
                .map(|(&id, target)| (id, target.name())),
        ) {
            let v = plan.views.get(&id)?;
            exports.push(Export {
                id: id.0,
                name: key.into(),
                kind: ExportKind::View,
                description: None,
                parameters: vec![],
                rows: Some(schema.rows(v.row_type, v.query, None)?),
                event: None,
                result: None,
                needs_person: false,
                callable: None,
                effects: vec!["read".into()],
                requirements: vec![],
                work: work(plan, v.query)?,
            });
        }
        for (id, q) in &interface.queries {
            exports.push(Export {
                id: id.0,
                name: name(&q.name.current)?,
                kind: ExportKind::Query,
                description: None,
                parameters: caller(&mut schema, &q.parameters)?,
                rows: Some(schema.rows(q.row_type, q.query, None)?),
                event: None,
                result: None,
                needs_person: false,
                callable: None,
                effects: vec!["read".into()],
                requirements: vec![],
                work: q.work.clone(),
            });
        }
    }

    let outside = outside(plan);
    for (&id, v) in &interface.verbs {
        let handler = plan.handlers.get(&v.handler)?;
        if handler.exported_verb != Some(id) {
            continue;
        }
        let required = verb_role(plan, v.handler).unwrap_or(Role::Reader);
        let mut requirements = vec![required.name().into()];
        if let Some(policy) = v.caller_requirements {
            requirements.push(format!("policy({})", policy.0));
        }
        if let TypeDef::Row { fields } = plan.types.get(v.argument_row_type.0 as usize)? {
            for (field, ty) in fields {
                if let Some(policy) = ty.requires_integrity {
                    requirements.push(format!("field({},{})", field.0, policy.0));
                }
            }
        }
        let callable = if access < required {
            Callable::DoesNotMeet
        } else if requirements.len() > 1 {
            Callable::AtCommit
        } else {
            Callable::Meets
        };
        if access == Role::Sender && callable == Callable::DoesNotMeet {
            continue;
        }
        exports.push(Export {
            id: id.0,
            name: name(&v.name.current)?,
            kind: ExportKind::Verb,
            description: None,
            parameters: vec![],
            rows: None,
            event: Some(schema.ty(v.argument_row_type, 0)?),
            result: Some(if interface.opened_handlers.contains(&v.handler) {
                Type::Opened(Box::new(schema.ty(v.result, 0)?))
            } else {
                schema.ty(v.result, 0)?
            }),
            needs_person: plan.needs_gesture(v),
            callable: Some(callable),
            effects: effects(&v.effects, outside.contains(&v.handler)),
            requirements,
            work: v.work.clone(),
        });
    }
    if let Some(bytes) = lock {
        let lock =
            commonfabric_core_compiler::PlanLock::parse(std::str::from_utf8(bytes).ok()?).ok()?;
        let verb_fields = lock.verb_fields();
        for export in &mut exports {
            if export.kind == ExportKind::Verb
                && let Some(names) = verb_fields.get(&export.id)
                && let Some(Type::Record(fields)) = &mut export.event
            {
                for field in fields {
                    field.name = names.get(field.id as usize)?.clone();
                }
            }
            if export.kind == ExportKind::View
                && !interface.presentations.contains_key(&ViewId(export.id))
                && let Some((key, _)) = lock.views.active.iter().find(|(_, id)| **id == export.id)
            {
                export.name = key.rsplit('.').next()?.to_owned();
            }
            // A direct scan retains the relation's permanent field IDs.
            // A derived column with the same integer may have another name.
            if !matches!(export.kind, ExportKind::View | ExportKind::Query) {
                continue;
            }
            let query = match export.kind {
                ExportKind::View => plan.views.get(&ViewId(export.id))?.query,
                _ => interface.queries.get(&ExportQueryId(export.id))?.query,
            };
            let query = plan.queries.get(&query)?;
            if let Operator::Scan { relation } =
                query.nodes.get(query.output.node.0 as usize)?.operator
                && let Some(names) = lock.fields.get(&relation.0)
                && let Some(Type::Record(fields)) = &mut export.rows
            {
                for field in fields {
                    if let Some((name, _)) = names.active.iter().find(|(_, id)| **id == field.id) {
                        field.name = name.clone();
                    }
                }
            }
        }
    }
    let mut indexes = vec![];
    for export in &exports {
        let query = match export.kind {
            ExportKind::Output | ExportKind::View => plan.views.get(&ViewId(export.id))?.query,
            ExportKind::Query => interface.queries.get(&ExportQueryId(export.id))?.query,
            _ => continue,
        };
        let Some(read) = interface.index_reads.get(&query) else {
            continue;
        };
        let IndexDef::Ordered { keys } = &plan.relations[&read.relation].indexes[&read.index]
        else {
            return None;
        };
        let keys = keys
            .iter()
            .map(|key| {
                let name = match key.column {
                    OrderColumn::Field { field } => format!("field({})", field.0),
                    OrderColumn::InputOrder => "input-order".into(),
                    OrderColumn::RowIdentity => "row-id".into(),
                };
                format!(
                    "{name} {}",
                    if key.direction == Direction::Ascending {
                        "asc"
                    } else {
                        "desc"
                    }
                )
            })
            .collect();
        let expr = commonfabric_core_verify::declared_lookup(plan, query)?;
        let mut expression = export.name.clone();
        if let Some(test) = expr.filter.tests.first() {
            let Operand::Argument { argument, member } = &test.value else {
                return None;
            };
            let source = match argument {
                QueryArgument::Constant { id } => format!("constant({})", id.0),
                QueryArgument::Parameter { id } => format!("parameter({})", id.0),
                _ => return None,
            };
            let member = member.map_or_else(String::new, |n| format!(".{n}"));
            expression.push_str(&format!(
                " filter(field({}) === {source}{member})",
                test.field.0
            ));
        }
        if let Some((field, direction)) = expr.sort {
            let order = if direction == Direction::Ascending {
                "asc"
            } else {
                "desc"
            };
            expression.push_str(&format!(" sort(field({}) {order})", field.0));
        }
        if expr.window.is_some() {
            expression.push_str(" slice");
        }
        indexes.push(commonfabric_core_abi::describe::DeclaredIndex {
            relation: read.relation.0,
            index: read.index.0,
            query: query.0,
            expression,
            keys,
        });
    }
    Some(Described {
        origins: None,
        indexes,
        existence: None,
        seq: 1,
        request_id: request.request_id,
        lineage: plan.header.lineage,
        plan_hash: hash,
        system: false,
        exports,
    })
}

pub(crate) use commonfabric_core_exec::space_instance::declared_role as verb_role;

/// CALL-8. Returns the arguments of an event for the verb `id` of `previous`
/// under the numbers of `current`, if `current` takes them.
pub(crate) fn moved_arguments(
    previous: &ExecutablePlan,
    current: &ExecutablePlan,
    id: VerbId,
    arguments: &[u8],
) -> Option<Vec<u8>> {
    if !same_call(previous, current, id) {
        return None;
    }
    // Admission refuses an event without an argument record.
    if arguments.is_empty() {
        return Some(Vec::new());
    }
    let sent = Arguments::exported(previous, id)?;
    let received = Arguments::exported(current, id)?;
    let public = commonfabric_core_kernel::LabelDictionary::new().public();
    commonfabric_core_abi::Core::renumbered_arguments(arguments, &public, |id| {
        Some(sent.slot(FieldId(id), &received)?.0)
    })
}

/// CALL-8 compares the permanent verb's input and caller requirements across
/// retained plans. A body, result type or display name can change independently.
/// The arguments are matched by name, and the later plan can have more optional
/// ones. Two plans of which one states no names have to have equal rows.
fn same_call(previous: &ExecutablePlan, current: &ExecutablePlan, id: VerbId) -> bool {
    let (Some(a), Some(b)) = (
        previous.interface.verbs.get(&id),
        current.interface.verbs.get(&id),
    ) else {
        return false;
    };
    let same_policy = |a: Option<PolicyId>, b: Option<PolicyId>| match (a, b) {
        (None, None) => true,
        (Some(a), Some(b)) => previous
            .policies
            .get(&a)
            .is_some_and(|value| Some(value) == current.policies.get(&b)),
        _ => false,
    };
    if previous.header.lineage != current.header.lineage
        || !same_policy(a.caller_requirements, b.caller_requirements)
        || verb_role(previous, a.handler) != verb_role(current, b.handler)
    {
        return false;
    }
    let (Some(sent), Some(received)) = (
        Arguments::exported(previous, id),
        Arguments::exported(current, id),
    ) else {
        return false;
    };
    let (Some(TypeDef::Row { fields: a }), Some(TypeDef::Row { fields: b })) = (
        previous.types.get(sent.row.0 as usize),
        current.types.get(received.row.0 as usize),
    ) else {
        return false;
    };
    let named = sent.names.is_some() && received.names.is_some();
    if !named && a.len() != b.len() {
        return false;
    }
    let same_field = |a: &FieldType, b: &FieldType| {
        a.optional == b.optional && same_policy(a.requires_integrity, b.requires_integrity)
    };
    let mut pending = Vec::new();
    let mut supplied = std::collections::BTreeSet::new();
    for (&id, field) in a {
        let slot = sent.slot(id, &received);
        let Some((slot, other)) = slot.and_then(|slot| Some((slot, b.get(&slot)?))) else {
            return false;
        };
        if !same_field(field, other) {
            return false;
        }
        supplied.insert(slot);
        pending.push((field.ty, other.ty));
    }
    if b.iter()
        .any(|(id, field)| !field.optional && !supplied.contains(id))
    {
        return false;
    }
    // Compare the type graph directly. The public description intentionally
    // presents sets as arrays and hides the distinction between reference kinds.
    let mut seen = std::collections::BTreeSet::new();
    while let Some((x, y)) = pending.pop() {
        if !seen.insert((x, y)) {
            continue;
        }
        if seen.len() > 65536 {
            return false;
        }
        let (Some(x), Some(y)) = (
            previous.types.get(x.0 as usize),
            current.types.get(y.0 as usize),
        ) else {
            return false;
        };
        let mut field = |left: &FieldType, right: &FieldType| {
            pending.push((left.ty, right.ty));
            same_field(left, right)
        };
        match (x, y) {
            (TypeDef::Row { fields: a }, TypeDef::Row { fields: b }) => {
                if a.len() != b.len()
                    || !a
                        .iter()
                        .all(|(id, f)| b.get(id).is_some_and(|g| field(f, g)))
                {
                    return false;
                }
            }
            (TypeDef::Record { fields: a }, TypeDef::Record { fields: b }) => {
                if a.len() != b.len()
                    || !a
                        .iter()
                        .all(|(id, f)| b.get(id).is_some_and(|g| field(f, g)))
                {
                    return false;
                }
            }
            (TypeDef::Array { element: a }, TypeDef::Array { element: b })
            | (TypeDef::Set { element: a }, TypeDef::Set { element: b })
            | (TypeDef::Optional { value: a }, TypeDef::Optional { value: b })
            | (TypeDef::Available { value: a }, TypeDef::Available { value: b }) => {
                pending.push((*a, *b))
            }
            (TypeDef::Map { key: a, value: u }, TypeDef::Map { key: b, value: v }) => {
                pending.extend([(*a, *b), (*u, *v)])
            }
            (TypeDef::Union { cases: a }, TypeDef::Union { cases: b }) => {
                if !a.keys().eq(b.keys()) {
                    return false;
                }
                pending.extend(a.values().copied().zip(b.values().copied()));
            }
            (
                TypeDef::Signature {
                    parameters: a,
                    result: u,
                },
                TypeDef::Signature {
                    parameters: b,
                    result: v,
                },
            ) => {
                if a.len() != b.len() {
                    return false;
                }
                pending.extend(a.iter().copied().zip(b.iter().copied()));
                pending.push((*u, *v));
            }
            (TypeDef::Reference { kind: a }, TypeDef::Reference { kind: b }) => {
                use RefKind::*;
                match (a, b) {
                    (RowRef { row_type: u }, RowRef { row_type: v })
                    | (Collection { row_type: u }, Collection { row_type: v })
                    | (Output { row_type: u }, Output { row_type: v })
                    | (Query { signature: u }, Query { signature: v })
                    | (Verb { signature: u }, Verb { signature: v }) => pending.push((*u, *v)),
                    (
                        FieldRef {
                            row_type: u,
                            field: a,
                        },
                        FieldRef {
                            row_type: v,
                            field: b,
                        },
                    )
                    | (
                        Writable {
                            row_type: u,
                            field: a,
                        },
                        Writable {
                            row_type: v,
                            field: b,
                        },
                    ) if a == b => pending.push((*u, *v)),
                    (
                        PerRowRef {
                            interface: a,
                            owner: u,
                        },
                        PerRowRef {
                            interface: b,
                            owner: v,
                        },
                    ) if a == b => pending.push((*u, *v)),
                    _ if a == b => {}
                    _ => return false,
                }
            }
            _ if x == y => {}
            _ => return false,
        }
    }
    true
}

/// The debug frame has names and spans but no prose field. Only explicitly
/// public export documentation in the entry module may cross READ-5.
pub(crate) fn descriptions(description: &mut Described, text: &str) {
    for line in text.lines() {
        let Some(doc) = line.trim().strip_prefix("/// @description ") else {
            continue;
        };
        let Some((name, body)) = doc.split_once(' ') else {
            continue;
        };
        if body.is_empty() || body.len() > 2048 {
            continue;
        }
        if let Some(export) = description.exports.iter_mut().find(|e| e.name == name) {
            export.description = Some(body.into());
        }
    }
}

#[test]
fn repeated_names_share_the_wire_limit_and_fall_back_together() {
    let word = Text::from("ab");
    let mut attempts = 0;
    let result = Names::project(|names| {
        attempts += 1;
        names.remaining = 15;
        if names.records {
            let first = names.take(&word)?;
            assert_eq!(names.remaining, 7);
            return Some([first, names.take(&word)?]);
        }
        Some(["0".to_owned(), "1".to_owned()])
    });
    assert_eq!(result.unwrap(), ["0", "1"]);
    assert_eq!(attempts, 2);
    let result = Names::project(|names| {
        names.expanded = names.records;
        // The names fit but the completed frame does not.
        (!names.records).then_some(42)
    });
    assert_eq!(result, Some(42));
    let bad = Text::from_utf16(&[0xd800]);
    let result = Names::project(|names| {
        if names.records {
            let _ = names.take(&bad);
        }
        Some(names.records)
    });
    assert_eq!(result, Some(false));
    assert_eq!(Names::project(|_| None::<()>), None);
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_abi::Core;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, PlanLock, compile_in_process,
    };
    use commonfabric_core_exec::Value;
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_protocol::argument::{Argument, encode_arguments};

    /// Compiles a pattern whose only verb has these arguments.
    fn version(arguments: &str, lock: Option<PlanLock>) -> (ExecutablePlan, PlanLock) {
        let source = r#"
import {pattern,handler,type PatternState,type Default} from "@commonfabric/pattern-language";
type State = {n:Default<number,0>};
const move = handler<ARGUMENTS,State>((_,s)=>{s.n=s.n+1;});
export const Page = pattern((s:PatternState<State>)=>({move:move(s)}));
"#;
        let response = compile_in_process(&CompileRequest {
            entry: "main.tsx".into(),
            modules: [("main.tsx".into(), source.replace("ARGUMENTS", arguments))].into(),
            lock_mode: match lock {
                Some(_) => LockMode::Update,
                None => LockMode::Init,
            },
            lock,
            edits: Default::default(),
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let plan = decode_executable(&compiled.plan_bytes).unwrap();
        (plan, compiled.updated_lock)
    }

    #[test]
    fn a_verb_describes_an_effect_reached_through_a_cycle_of_calls() {
        let (mut plan, _) = version("void", None);
        let (&first, def) = plan.handlers.first_key_value().unwrap();
        let second = HandlerId(first.0 + 1);
        let mut other = def.clone();
        other
            .effects
            .sends
            .insert(EventTarget::Handler { handler: first });
        plan.handlers.insert(second, other);
        plan.handlers
            .get_mut(&first)
            .unwrap()
            .effects
            .sends
            .insert(EventTarget::Handler { handler: second });
        assert!(outside(&plan).is_empty());
        let describe = |plan: &ExecutablePlan| {
            effects(
                &plan.handlers[&first].effects,
                outside(plan).contains(&first),
            )
        };
        assert!(describe(&plan).contains(&"send-internal".into()));
        let mut invite = plan.clone();
        invite
            .handlers
            .get_mut(&second)
            .unwrap()
            .effects
            .sends
            .insert(EventTarget::Space {
                action: SpaceAction::GiveReader,
            });
        assert!(describe(&invite).contains(&"send".into()));
        plan.handlers
            .get_mut(&second)
            .unwrap()
            .effects
            .effects
            .insert(EffectId(1));
        assert!(describe(&plan).contains(&"send".into()));
    }

    /// The numbers that an event with the texts "a", "b", … has under `next`.
    fn moved(old: &ExecutablePlan, next: &ExecutablePlan) -> Option<Vec<(u32, String)>> {
        let (&verb, export) = old.interface.verbs.first_key_value().unwrap();
        let TypeDef::Row { fields } = &old.types[export.argument_row_type.0 as usize] else {
            panic!()
        };
        let texts = ["a", "b", "c"].map(|text| Argument::Text(text.into()));
        let arguments = (0..).zip(texts).take(fields.len()).collect();
        let bytes = encode_arguments(&arguments).unwrap();
        let moved = moved_arguments(old, next, verb, &bytes)?;
        let public = LabelDictionary::new().public();
        let Value::Record(fields) = &*Core::pending_arguments(&moved, &public).unwrap().value
        else {
            panic!()
        };
        let fields = fields.iter().map(|(&id, field)| {
            let Value::Text(text) = &*field.value else {
                panic!("{field:?}")
            };
            (id, String::from_utf16(&text.to_utf16()).unwrap())
        });
        Some(fields.collect())
    }

    #[test]
    fn an_event_of_an_earlier_plan_moves_its_arguments_by_name() {
        let (old, lock) = version("{from:string;to:string}", None);
        let next = |arguments| version(arguments, Some(lock.clone())).0;
        let unnamed = |plan: &ExecutablePlan| {
            let mut plan = plan.clone();
            plan.interface.verb_arguments.clear();
            plan
        };
        let texts = |fields: [(u32, &str); 2]| {
            let fields = fields.map(|(id, text)| (id, text.to_string()));
            Some(fields.to_vec())
        };
        let same = next("{to:string;from:string}");
        let renamed = next("{sender:string;receiver:string}");
        let wider = next("{amount?:number;from:string;to:string}");
        let stricter = next("{amount:number;from:string;to:string}");
        let unlike = next("{from:string;to:number}");
        let swapped = next("{from:string;until:string}");
        assert_eq!(moved(&old, &same), texts([(0, "a"), (1, "b")]));
        assert_eq!(moved(&old, &wider), texts([(1, "a"), (2, "b")]));
        for next in [&renamed, &stricter, &unlike, &swapped] {
            assert_eq!(moved(&old, next), None);
        }
        // Without names only the numbers and types can be compared. A verb
        // with a further argument has other numbers.
        for next in [&same, &renamed] {
            let kept = texts([(0, "a"), (1, "b")]);
            assert_eq!(moved(&unnamed(&old), next), kept);
            assert_eq!(moved(&old, &unnamed(next)), kept);
        }
        for next in [&wider, &stricter, &unlike] {
            assert_eq!(moved(&unnamed(&old), next), None);
            assert_eq!(moved(&old, &unnamed(next)), None);
        }
    }

    /// The page names such a row by the event that creates it and by its place
    /// there, because the row has no identifier before that event has run.
    #[test]
    fn an_event_moves_an_argument_that_a_waiting_event_creates() {
        let (old, lock) = version("{from:string;to:string}", None);
        let (wider, _) = version("{amount?:number;from:string;to:string}", Some(lock));
        let (&verb, _) = old.interface.verbs.first_key_value().unwrap();
        let event = |numbers: [u32; 2]| {
            let mut write = commonfabric_core_protocol::wire::Writer::payload();
            write.u32(2).unwrap();
            write.u32(numbers[0]).unwrap();
            write.byte(20).unwrap();
            write.u32(3).unwrap();
            commonfabric_core_protocol::payload::blob_out(&mut write, &[7; 32]).unwrap();
            write.bytes(&[8; 32]).unwrap();
            write.u64(1).unwrap();
            write.u32(numbers[1]).unwrap();
            write.bytes(&[1, 1]).unwrap();
            write.finish()
        };
        let moved = |next| moved_arguments(&old, next, verb, &event([0, 1]));
        assert_eq!(moved(&old), Some(event([0, 1])));
        assert_eq!(moved(&wider), Some(event([1, 2])));
    }

    #[test]
    fn an_event_without_arguments_reaches_a_verb_that_got_an_optional_one() {
        let (old, lock) = version("void", None);
        let (wider, _) = version("{amount?:number}", Some(lock.clone()));
        let (stricter, _) = version("{amount:number}", Some(lock));
        assert_eq!(moved(&old, &wider), Some(vec![]));
        assert_eq!(moved(&old, &stricter), None);
    }
}
