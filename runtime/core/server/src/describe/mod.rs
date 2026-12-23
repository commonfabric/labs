//! The public interface is a projection of the installed declarations.

mod delivery;

mod space;
use crate::resolve::SessionIds;
use commonfabric_core_abi::describe::{
    Callable, Describe, Described, Export, ExportKind, Field, Type,
};
use commonfabric_core_exec::roles::Role;
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::events::PrincipalId;
pub(crate) use delivery::Delivery;
pub use space::{ROW, ReferencedRow};
pub(crate) use space::{clearance, clearance_at, visible, visible_in};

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

struct Schema<'a> {
    plan: &'a ExecutablePlan,
    remaining: usize,
}

impl Schema<'_> {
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
                    .map(|(i, f)| self.field(*i, f, next))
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
                        Some(Field {
                            id,
                            name: name(n)?,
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
            TypeDef::FunctionLocal { .. } | TypeDef::Signature { .. } => return None,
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

fn effects(summary: &EffectSummary) -> Vec<String> {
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
        ("send", !summary.sends.is_empty()),
    ] {
        if present {
            result.push(effect.into());
        }
    }
    result.extend(summary.effects.iter().map(|e| format!("effect({})", e.0)));
    result
}

/// Merges the public declarations of authenticated providers. Mask names from
/// the plan before filtering by role so a withheld verb still shadows its peer.
pub(crate) fn describe_path(
    store: &commonfabric_core_store::binding::Store,
    request: &Describe,
    mut describe: impl FnMut(&Describe) -> Option<(std::sync::Arc<ExecutablePlan>, Described)>,
) -> Option<Described> {
    use commonfabric_core_abi::describe::ExportOrigin;
    let mut current = request.clone();
    let (mut plan, mut result) = describe(&current)?;
    if plan.interface.delegate.is_none() {
        return Some(result);
    }
    let mut path = crate::resolve::ExportPath::default();
    let mut origins = std::collections::BTreeMap::new();
    let mut reserved = std::collections::BTreeSet::new();
    let mut hash = result.plan_hash;
    loop {
        let Some(instance) = path.next(store, current.instance, hash, &plan).ok()? else {
            break;
        };
        let reservations = crate::resolve::lock::retained(store, hash, plan.header.lineage).ok()?;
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
) -> Option<Described> {
    let mut schema = Schema {
        plan,
        remaining: 65536,
    };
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

    // The routing index covers every possible backing column. A description
    // knows the installation's binding, so it can distinguish two columns
    // with the same row type and different write requirements.
    let bindings = std::cell::OnceCell::new();
    let needs_review = |handler: HandlerId| {
        if plan.field_actions(handler).next().is_none() {
            return false;
        }
        let inputs = bindings.get_or_init(|| {
            let mut policy = commonfabric_core_exec::client::BrowserPolicy {
                instance: request.instance,
                ..Default::default()
            };
            crate::directory::application::bind_inputs(
                plan,
                lock,
                &mut policy,
                &Default::default(),
                &mut Vec::new(),
                &commonfabric_core_kernel::LabelDictionary::new().public(),
            )?;
            Some(policy.inputs)
        });
        // A configured singleton can lack a lock. In that case keep the
        // conservative answer for this writer without hiding other verbs.
        !matches!(
            commonfabric_core_exec::cfc::ReviewTarget::resolve(plan, handler, |input| inputs
                .as_ref()?
                .get(&input)
                .cloned()),
            Ok(None)
        )
    };

    for (&id, v) in &interface.verbs {
        let handler = plan.handlers.get(&v.handler)?;
        if handler.exported_verb != Some(id) {
            continue;
        }
        let required = verb_role(plan, v.handler);
        let mut requirements = vec![
            match required {
                Role::Sender => "sender",
                Role::Owner => "owner",
                Role::Writer => "writer",
                Role::Reader => "reader",
            }
            .into(),
        ];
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
        // SHARE-14 defaults every verb without an explicit role to writer.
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
            needs_person: interface.reviewed_writers.contains(&v.handler)
                || interface.trusted_actions.contains_key(&v.handler)
                || v.caller_requirements
                    .is_some_and(|id| plan.policies[&id].condition(atom_kind::UI_ACTION).is_some())
                || needs_review(v.handler),
            callable: Some(callable),
            effects: effects(&v.effects),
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
        let expr = commonfabric_core_verify::row_lookup(plan, query)?;
        let mut expression = export.name.clone();
        if let Some(eq) = expr.equality {
            let source = match eq.argument {
                QueryArgument::Constant { id } => format!("constant({})", id.0),
                QueryArgument::Parameter { id } => format!("parameter({})", id.0),
                _ => return None,
            };
            let member = eq.member.map_or_else(String::new, |n| format!(".{n}"));
            expression.push_str(&format!(
                " filter(field({}) === {source}{member})",
                eq.field.0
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
        exports,
    })
}

/// The checked interface declares the minimum role for each handler.
pub(crate) fn verb_role(plan: &ExecutablePlan, handler: HandlerId) -> Role {
    if plan.interface.owner_handlers.contains(&handler) {
        Role::Owner
    } else if plan.interface.sender_handlers.contains(&handler) {
        Role::Sender
    } else {
        Role::Writer
    }
}

/// CALL-8 compares the permanent verb's input and caller requirements across
/// retained plans. A body, result type or display name can change independently.
pub(crate) fn same_call(previous: &ExecutablePlan, current: &ExecutablePlan, id: VerbId) -> bool {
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
    // Compare the type graph directly. The public description intentionally
    // presents sets as arrays and hides the distinction between reference kinds.
    let mut pending = vec![(a.argument_row_type, b.argument_row_type)];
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
            left.optional == right.optional
                && same_policy(left.requires_integrity, right.requires_integrity)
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
fn a_writable_parameter_uses_the_installed_column_for_review() {
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    let source = r#"
        import {pattern,handler,type PatternState,type Default,type TrustedActionWrite} from "@commonfabric/pattern-language";
        type State = {saved: TrustedActionWrite<Default<boolean,false>,typeof save,"Save","SaveSurface">};
        const save = handler<{},State>((_,s)=>{s.saved=true});
        export default pattern((s:PatternState<State>)=>({save:save(s), saved:s.saved}));
    "#;
    let response = compile_in_process(&CompileRequest {
        entry: "main.tsx".into(),
        modules: [("main.tsx".into(), source.into())].into(),
        edits: Default::default(),
        lock: None,
        lock_mode: LockMode::Init,
        limits: Default::default(),
    });
    let CompileResponse::Analyzed {
        executable: Some(compiled),
        ..
    } = response
    else {
        panic!("{response:?}")
    };
    let mut plan = decode_executable(&compiled.plan_bytes).unwrap();
    let lock = compiled.updated_lock.to_json().unwrap();
    let needs_review = |plan: &ExecutablePlan, lock: Option<&[u8]>| {
        let request = Describe {
            request_id: 1,
            space: [1; 32],
            instance: [2; 32],
        };
        describe_plan(&request, Role::Owner, PlanHash([3; 32]), plan, lock)
            .unwrap()
            .exports
            .into_iter()
            .find(|e| e.name == "save")
            .unwrap()
            .needs_person
    };
    assert!(needs_review(&plan, Some(lock.as_bytes())));
    // A second relation has the same type and retains its ceiling. The
    // installed input still names the original, now unprotected column.
    let (&id, relation) = plan
        .relations
        .iter()
        .find(|(_, r)| r.fields.values().any(|f| f.write_ceiling.is_some()))
        .unwrap();
    plan.relations.insert(RelationId(9001), relation.clone());
    for field in plan.relations.get_mut(&id).unwrap().fields.values_mut() {
        field.write_ceiling = None;
    }
    assert!(needs_review(&plan, None));
    assert!(!needs_review(&plan, Some(lock.as_bytes())));
    let writer = plan.interface.verbs.values().next().unwrap().handler;
    plan.interface.reviewed_writers.insert(writer);
    assert!(needs_review(&plan, Some(lock.as_bytes())));
}
