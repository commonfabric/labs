//! Checks installer data against the verified relation and field types.

use super::*;
use commonfabric_core_exec::{Datum, Reference, RowKey};
use commonfabric_core_store::instances::{Binding, Source};
use serde_json::Value as Json;

pub(super) type Seeds = BTreeMap<(RelationKey, [u8; 32]), Row>;

/// The values bound to an instance's inputs with their label classes, by the
/// column that holds each input.
pub(crate) type Bound = BTreeMap<FieldUse, (Stored, u32)>;

/// Reads a binding that carries its own value. A read-through reference is
/// resolved for each read, and a query has no value.
pub(crate) fn bound_value(binding: &Binding) -> Option<(Stored, u32)> {
    Some(match &binding.source {
        Source::Value(value) => (value.value.clone(), value.label),
        Source::Instance(edge) => (Stored::Ref(edge.instance), edge.label),
        Source::Verb(edge) => (Stored::Ref(edge.handle), edge.target.label),
        Source::Query { .. } | Source::Reference(_) => return None,
    })
}

/// A binding stays with the instance when a later plan removes its input.
/// That one has no column.
pub(crate) fn bound_columns(
    inputs: &BTreeMap<InputId, FieldUse>,
    bindings: &BTreeMap<InputId, Binding>,
) -> Bound {
    bindings
        .iter()
        .filter_map(|(input, binding)| Some((inputs.get(input)?.clone(), bound_value(binding)?)))
        .collect()
}

impl BrowserBindings {
    pub(super) fn seed_rows(
        &self,
        plan: &ExecutablePlan,
        state: &install::State,
        labels: &LabelStore,
        state_id: impl Fn(RelationId, Option<PrincipalId>) -> [u8; 32],
    ) -> HostResult<Seeds> {
        let mut rows = Seeds::new();
        let mut specs = BTreeMap::new();
        for field in state.inputs.values() {
            specs.entry(field.relation).or_insert(None);
        }
        let rows_to_seed = &state.rows;
        for spec in rows_to_seed {
            let relation = RelationId(spec.relation);
            if plan.relations.contains_key(&relation)
                && specs.insert(relation, Some(spec)).flatten().is_some()
            {
                return Err("Duplicate seed relation".into());
            }
        }
        let mut references = BTreeSet::new();
        let mut unwritten = BTreeSet::new();
        for (relation, spec) in specs {
            let def = &plan.relations[&relation];
            if def.scope == Scope::PerSession {
                if spec.is_some() {
                    return Err("Session state uses plan defaults".into());
                }
                continue;
            }
            let per_user = def.scope == Scope::PerUser;
            let each = per_user || spec.is_some_and(|s| s.each_principal);
            let subject_id = spec
                .and_then(|s| s.subject.as_ref())
                .map(|name| {
                    self.principals
                        .iter()
                        .copied()
                        .find(|p| subject(*p) == *name)
                        .ok_or("Unknown seed principal")
                })
                .transpose()?;
            if each && subject_id.is_some() {
                return Err("Ambiguous seed principal".into());
            }
            let actors = if each {
                self.principals.iter().copied().map(Some).collect()
            } else {
                vec![subject_id]
            };
            for actor in actors {
                let id = state_id(relation, actor.filter(|_| each));
                let k = key(plan, relation);
                let mut row = empty(
                    id,
                    actor.filter(|_| each).map_or(state.owner, |p| p.0),
                    actor.filter(|_| per_user).map_or(0, partition),
                    &self.indexes[&k],
                );
                defaults(
                    plan,
                    def,
                    labels,
                    &mut row,
                    actor.filter(|_| per_user && spec.is_none()),
                )?;
                if spec.is_none() {
                    bind(relation, def, &state.bound, &mut row);
                }
                if let Some(spec) = spec {
                    let public = labels.dictionary().public();
                    let name = actor.map(subject);
                    let mut resolve = |r: RelationId| {
                        let each = plan
                            .relations
                            .get(&r)
                            .is_some_and(|d| d.scope == Scope::PerUser)
                            || rows_to_seed
                                .iter()
                                .any(|s| s.relation == r.0 && s.each_principal);
                        let target = state_id(r, actor.filter(|_| each));
                        references.insert((key(plan, r), target));
                        RowKey {
                            relation: r,
                            id: Id::from_bytes(target),
                        }
                    };
                    for (&field, source) in &spec.fields {
                        let column = def
                            .fields
                            .get(&FieldId(field))
                            .ok_or("Unknown seed column")?;
                        let datum = value(
                            plan,
                            column.ty.ty,
                            source,
                            name.as_deref(),
                            &public,
                            &mut resolve,
                        )?;
                        row.fields.insert(
                            field,
                            checked(client::encode_field(plan, column.ty.ty, &datum))?,
                        );
                    }
                    if def
                        .fields
                        .iter()
                        .any(|(id, f)| required(plan, &f.ty) && !row.fields.contains_key(&id.0))
                    {
                        return Err("Missing required seed column".into());
                    }
                    for &field in &spec.attest {
                        if !spec.fields.contains_key(&field) {
                            return Err("Missing attested field".into());
                        }
                        let subject = name
                            .clone()
                            .ok_or("Attestation requires an authorized subject")?;
                        row.field_labels.insert(
                            field,
                            class(
                                labels,
                                claim(IntegrityAtom::RepresentsPrincipal { subject }),
                            )?,
                        );
                    }
                }
                index_classes(&mut row, def, labels, |shape| labels.find_class(shape))?;
                if per_user && spec.is_none() {
                    unwritten.insert((k, id));
                }
                rows.insert((k, id), row);
            }
        }
        if references.iter().any(|k| !rows.contains_key(k)) {
            return Err("Unknown seed row reference".into());
        }
        // User state reads as its defaults until the person writes it. Only a
        // reference from another seed needs the row in the store.
        rows.retain(|k, _| !unwritten.contains(k) || references.contains(k));
        Ok(rows)
    }
}

fn defaults(
    plan: &ExecutablePlan,
    def: &RelationDef,
    labels: &LabelStore,
    row: &mut Row,
    actor: Option<PrincipalId>,
) -> HostResult<()> {
    let public = labels.dictionary().public();
    for (&field, column) in &def.fields {
        if empty_selection(plan, column)
            && let Some(principal) = actor
        {
            let claim = claim(IntegrityAtom::RepresentsPrincipal {
                subject: subject(principal),
            });
            row.field_labels.insert(field.0, class(labels, claim)?);
        }
        if let Some(c) = column.default {
            let Constant::Value { value, .. } = &plan.constants[c.0 as usize] else {
                return Err("Invalid state default".into());
            };
            let datum = commonfabric_core_exec::eval::constant_datum(value, &public);
            row.fields.insert(
                field.0,
                checked(client::encode_field(plan, column.ty.ty, &datum))?,
            );
        }
    }
    Ok(())
}

/// Puts the values bound to the inputs of a relation into its first row. A
/// collaborative text with neither a value nor a default starts empty.
fn bind(relation: RelationId, def: &RelationDef, bound: &Bound, row: &mut Row) {
    for (column, (value, label)) in bound {
        if column.relation == relation {
            row.fields.insert(column.field.0, value.clone());
            row.field_labels.insert(column.field.0, *label);
        }
    }
    for (&field, column) in &def.fields {
        if column.storage == StorageClass::CollaborativeText {
            let empty = || Stored::text(&Text::from(""));
            row.fields.entry(field.0).or_insert_with(empty);
        }
    }
}

impl BrowserBindings {
    /// Makes the user state of a configured root that its reader has not
    /// written yet. A directory instance binds its own defaults. Opening the
    /// space has stored the root's shared rows.
    ///
    /// `held` returns whether the row must not be made: the reader has it, or
    /// the caller cannot tell.
    pub(super) fn user_defaults(
        &self,
        plan: &ExecutablePlan,
        policy: &BrowserPolicy,
        reader: &Reader,
        labels: &LabelStore,
        held: impl Fn(RelationId) -> bool,
    ) -> HostResult<Vec<ConfirmedRow>> {
        if reader.selection.directory.is_some() {
            return Ok(vec![]);
        }
        let none = Bound::new();
        // The columns of an embedded pattern of another lineage can have the
        // same numbers.
        let bound = self
            .installations
            .get(&policy.instance)
            .filter(|state| state.lineage == plan.header.lineage)
            .map_or(&none, |state| &state.bound);
        missing_singletons(
            self.identity.as_ref().ok_or("Missing identity")?,
            plan,
            policy,
            bound,
            reader.principal,
            labels,
            |key, _| {
                let shared = plan.relations[&key.relation].scope != Scope::PerUser;
                Ok(shared || held(key.relation))
            },
        )
    }

    /// Collects the rows that a page gets for its reader, with the defaults of
    /// absent user state.
    pub(super) fn reader_rows(
        &self,
        root: &image::Root,
        release: Release,
        actor: ActingSession,
        labels: &LabelStore,
        relations: &BTreeSet<RelationId>,
    ) -> HostResult<Vec<ConfirmedRow>> {
        let (plan, policy) = (release.plan.executable(), release.policy);
        let reader = self.reader(actor.principal, policy.instance);
        let mut rows = world::rows(root, plan, reader.clone(), relations.iter().copied())?;
        if let Some(states) = self.call_states(release, actor, labels, relations)? {
            rows = rows
                .into_iter()
                .filter_map(|row| states.held(row))
                .collect();
        }
        let defaults = self.user_defaults(plan, policy, &reader, labels, |r| {
            !relations.contains(&r) || rows.iter().any(|row| row.relation == r)
        })?;
        rows.extend(defaults);
        Ok(rows)
    }
}

/// Makes the rows of a root's singletons that have none yet, with the plan's
/// defaults and the values bound to the root. A principal admitted after
/// installation has no initial singleton on disk. LANG-12 and LANG-113 give
/// that viewer a fresh user partition for Home wishes and user state. A shared
/// singleton has none when the installed plan is the first to declare it. The
/// first write persists the same row.
///
/// `held` says whether a singleton has a row. It has to report a row that the
/// viewer cannot read, because a default must not stand for that one.
pub(crate) fn missing_singletons(
    identity: &SpaceIdentity,
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    bound: &Bound,
    actor: PrincipalId,
    labels: &LabelStore,
    mut held: impl FnMut(RelationKey, &[u8; 32]) -> HostResult<bool>,
) -> HostResult<Vec<ConfirmedRow>> {
    let relations = policy
        .inputs
        .values()
        .map(|field| field.relation)
        .collect::<BTreeSet<_>>();
    let mut rows = Vec::new();
    for relation in relations {
        let def = &plan.relations[&relation];
        let user = match def.scope {
            Scope::PerSpace => None,
            Scope::PerUser => Some(actor),
            Scope::PerSession => continue,
        };
        let id = state_id(
            identity,
            plan.header.lineage,
            policy.instance,
            relation,
            user,
        );
        if held(key(plan, relation), &id)? {
            continue;
        }
        let row = default_singleton(plan, policy, relation, id, user, labels, bound)?;
        rows.push(ConfirmedRow {
            relation,
            row: row.into(),
        });
    }
    Ok(rows)
}

/// The predecessor of the first durable write to defaulted state.
pub(crate) fn default_singleton(
    plan: &ExecutablePlan,
    policy: &BrowserPolicy,
    relation: RelationId,
    id: [u8; 32],
    user: Option<PrincipalId>,
    labels: &LabelStore,
    bound: &Bound,
) -> HostResult<Row> {
    let def = &plan.relations[&relation];
    let owner = user.map_or(policy.instance, |p| p.0);
    let mut row = empty(id, owner, user.map_or(0, partition), &[]);
    defaults(plan, def, labels, &mut row, user)?;
    bind(relation, def, bound, &mut row);
    Ok(row)
}

// The writer can attest that a new user partition has no selected
// reference. A supplied value or a later write carries its own evidence.
pub(super) fn empty_selection(plan: &ExecutablePlan, column: &FieldDef) -> bool {
    let Some(requirement) = column.ty.requires_integrity else {
        return false;
    };
    let IntegrityExpr::Atom { atom } = unwrap_singleton(&plan.policies[&requirement].integrity)
    else {
        return false;
    };
    column.ty.optional
        && column.default.is_none()
        && matches!(
            plan.types[column.ty.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::RowRef { .. }
            }
        )
        && atom.kind == atom_kind::REPRESENTS_PRINCIPAL
        && atom.guards.is_empty()
        && atom.evidence.is_empty()
        && matches!(
            atom.parameters.as_slice(),
            [AtomParameter::Context {
                value: ContextValue::Principal
            }]
        )
}

pub(super) fn required(plan: &ExecutablePlan, field: &FieldType) -> bool {
    !field.optional && !matches!(plan.types[field.ty.0 as usize], TypeDef::Optional { .. })
}

fn value(
    plan: &ExecutablePlan,
    ty: TypeId,
    source: &Json,
    actor: Option<&str>,
    label: &commonfabric_core_kernel::TimedLabel,
    resolve: &mut impl FnMut(RelationId) -> commonfabric_core_exec::RowKey,
) -> HostResult<Datum> {
    let ty = &plan.types[ty.0 as usize];
    let mut child = |ty, v: &Json| value(plan, ty, v, actor, label, resolve);
    let result = match ty {
        TypeDef::Optional { value } => Value::Some(child(*value, source)?),
        TypeDef::Record { fields } => {
            let values = source
                .as_object()
                .ok_or("Expected seed record")?
                .iter()
                .map(|(k, v)| {
                    let id = k.parse()?;
                    Ok((
                        id,
                        child(fields.get(&id).ok_or("Unknown record field")?.ty, v)?,
                    ))
                })
                .collect::<HostResult<BTreeMap<_, _>>>()?;
            if fields
                .iter()
                .any(|(id, f)| required(plan, f) && !values.contains_key(id))
            {
                return Err("Missing required seed record field".into());
            }
            Value::Record(values)
        }
        TypeDef::Array { element } => Value::Array(
            source
                .as_array()
                .ok_or("Expected seed array")?
                .iter()
                .map(|v| child(*element, v))
                .collect::<HostResult<_>>()?,
        ),
        TypeDef::Reference {
            kind: RefKind::RowRef { row_type },
        } => {
            let id = u32::try_from(
                source
                    .get("row")
                    .and_then(Json::as_u64)
                    .ok_or("Expected seed row reference")?,
            )?;
            if plan.relations.get(&RelationId(id)).map(|r| r.row_type) != Some(*row_type) {
                return Err("Invalid seed reference type".into());
            }
            Value::Reference(Reference::Row(resolve(RelationId(id))))
        }
        TypeDef::String if source.get("context").and_then(Json::as_str) == Some("subject") => {
            Value::Text(actor.ok_or("Missing seed subject")?.into())
        }
        TypeDef::Principal if source.get("context").and_then(Json::as_str) == Some("principal") => {
            Value::Principal(actor.ok_or("Missing seed principal")?.into())
        }
        TypeDef::String => Value::Text(source.as_str().ok_or("Expected string")?.into()),
        TypeDef::Bool => Value::Bool(source.as_bool().ok_or("Expected boolean")?),
        TypeDef::Number => Value::Number(Number::new(source.as_f64().ok_or("Expected number")?)),
        TypeDef::Int => Value::Int(source.as_i64().ok_or("Expected integer")?),
        _ => return Err("Unsupported seed value".into()),
    };
    Ok(Datum::new(result, label.clone()))
}
