//! Resolves directory creation arguments against the installed executable and
//! its compiler lock. Collection occurrences are minted inside the writer turn.

use super::*;
use crate::{
    exec_core::{self, columns},
    plans::verified::Declared,
    protocol::ReasonClass,
    resolve::Passed,
};
use commonfabric_core_exec::space_instance::{
    AdminError, InitialState, PrincipalId, Role, following::plan_lock_in, initial_occurrence,
    stored_value,
};
use commonfabric_core_kernel::{Clearance, FactoredLabel, Label, MemoPosition, make_principal};
use commonfabric_core_store::{
    instances::{ExternalInstance, Instance, InstanceSource},
    schema::Value,
};
use std::collections::BTreeSet;

type Result<T> = std::result::Result<T, AdminError>;

pub(crate) fn has_reference(v: &Value) -> bool {
    match v {
        Value::Ref(_) => true,
        Value::Blob(file) => file.upload.is_none(),
        Value::Record(fields) => fields.values().any(has_reference),
        Value::Array(values) => values.iter().flatten().any(has_reference),
        Value::Union(_, Some(value)) => has_reference(value),
        _ => false,
    }
}

fn invalid() -> AdminError {
    ReasonClass::Invalid.into()
}

/// Refuses, with `class`, inputs whose label cannot be recorded. A failure to read
/// or write the database stays an error.
fn refusal(class: ReasonClass) -> impl Fn(commonfabric_core_store::labels::Error) -> AdminError {
    use commonfabric_core_store::{binding, labels::Error};
    move |error| match error {
        Error::Binding(error) => error.into(),
        Error::Decode(_) => binding::Error::Format("Cannot read labels").into(),
        Error::Kernel(_) | Error::Write(_) => class.into(),
    }
}

#[derive(Default)]
pub(in crate::directory) struct Inputs {
    pub bindings: BTreeMap<InputId, Binding>,
    pub external: Vec<ExternalInstance>,
    pub derived: BTreeSet<InputId>,
    pub empty_members: BTreeSet<InputId>,
    pub floor: Option<commonfabric_core_kernel::Label>,
    defaulted: BTreeMap<InputId, RelationId>,
    collections: BTreeMap<RelationId, Vec<BTreeMap<u32, Value>>>,
}

/// The directory presents an initially empty, instance-local member collection.
/// A configured root instead loads the collection from its installation.
pub(super) fn member_input(plan: &ExecutablePlan) -> Option<InputId> {
    plan.inputs.iter().find_map(|(&id, def)| {
        matches!(
            plan.types[def.ty.0 as usize],
            TypeDef::Reference {
                kind: RefKind::Members { .. }
            }
        )
        .then_some(id)
    })
}

/// A defaulted collection exposes row references during execution but
/// accepts records at creation. Scalar array fields have their own scope.
fn collection_type(plan: &ExecutablePlan, input: &InputDef) -> Option<TypeId> {
    let TypeDef::Array { element } = plan.types[input.ty.0 as usize] else {
        return None;
    };
    let TypeDef::Reference {
        kind: RefKind::RowRef { row_type },
    } = plan.types[element.0 as usize]
    else {
        return None;
    };
    let Constant::Value {
        ty,
        value: Literal::Array { elements },
    } = &plan.constants[input.default?.0 as usize]
    else {
        return None;
    };
    (input.kind == InputKind::Value
        && input.wish.is_none()
        && input.scope.is_none()
        && input.requires_integrity.is_none()
        && *ty == input.ty
        && elements.is_empty())
    .then_some(row_type)
}

/// LANG-14 records nonempty starting rows in the interface. For an empty
/// default, require the same plain stored shape as the verifier. Two inline
/// collections can share a row type, so the lock path selects the relation.
fn empty_collection(
    plan: &ExecutablePlan,
    lock: &PlanLock,
    path: &str,
    row_type: TypeId,
    singletons: &BTreeSet<TypeId>,
) -> Option<RelationId> {
    let id = RelationId(*lock.relations.active.get(path.strip_prefix("input:")?)?);
    let relation = plan.relations.get(&id)?;
    (!singletons.contains(&row_type)
        && !plan.interface.collection_defaults.contains_key(&id)
        && relation.row_type == row_type
        && relation.kind == RowKind::Record
        && relation.scope == Scope::PerSpace
        && relation.source == RelationSource::Stored
        && relation.owner_column.is_none()
        && relation.policies == RelationPolicies::default()
        && relation.fields.iter().all(|(&field, def)| {
            def.storage == StorageClass::Column
                && def.nested_path.is_none()
                && def.default.is_none()
                && def.write_ceiling.is_none()
                && def.floor.is_none()
                && def.ty.requires_integrity.is_none()
                && !plan.interface.field_scopes.contains_key(&FieldUse {
                    relation: id,
                    field,
                })
                && is_plain_scalar(&plan.types, def.ty.ty)
        }))
    .then_some(id)
}

impl Inputs {
    /// The checked arguments of an instance that a handler creates.
    pub fn owned(
        bindings: BTreeMap<InputId, Binding>,
        collections: BTreeMap<RelationId, Vec<BTreeMap<u32, Value>>>,
    ) -> Self {
        Self {
            bindings,
            collections,
            ..Self::default()
        }
    }

    pub fn new(plan: &ExecutablePlan, lock: Option<&[u8]>) -> Result<Self> {
        let mut result = Self::default();
        for (&id, default) in &plan.interface.collection_defaults {
            result.defaulted.insert(default.input, id);
        }
        let Some(bytes) = lock else { return Ok(result) };
        let lock = PlanLock::parse(std::str::from_utf8(bytes).map_err(|_| invalid())?)
            .map_err(|_| invalid())?;
        let singletons = plan
            .inputs
            .values()
            .filter_map(|input| match plan.types[input.ty.0 as usize] {
                TypeDef::Reference {
                    kind: RefKind::Writable { row_type, .. },
                } => Some(row_type),
                _ => None,
            })
            .collect();
        for (path, &number) in &lock.exports.active {
            let input = InputId(number);
            let Some(def) = plan.inputs.get(&input) else {
                continue;
            };
            if !result.defaulted.contains_key(&input)
                && let Some(row_type) = collection_type(plan, def)
                && let Some(id) = empty_collection(plan, &lock, path, row_type, &singletons)
            {
                result.defaulted.insert(input, id);
            }
            if path.starts_with("member:")
                || path.starts_with("capture:")
                    && matches!(
                        plan.types[def.ty.0 as usize],
                        TypeDef::Reference {
                            kind: RefKind::RowRef { .. }
                        }
                    )
                || matches!(
                    plan.types[def.ty.0 as usize],
                    TypeDef::Reference {
                        kind: RefKind::Collection { .. }
                    }
                )
            {
                result.derived.insert(input);
            }
        }
        Ok(result)
    }

    /// Both administration verbs receive text. Only a declared instance
    /// slot can turn an address into a checked edge.
    pub fn instance(
        &mut self,
        live: &Live,
        peer: &Peer,
        plan: &ExecutablePlan,
        hash: PlanHash,
        input: InputId,
        value: &Value,
    ) -> Result<bool> {
        use commonfabric_core_address::{Entity, parse_strict};
        let slot = plan.inputs.get(&input).ok_or_else(invalid)?;
        let Some(interface) =
            commonfabric_core_exec::space_instance::instance_interface(plan, slot)
        else {
            return Ok(false);
        };
        let (space, row) = match value {
            Value::Ref(row) => (live.core.space_id(), *row),
            Value::Text(bytes) => {
                let address = parse_strict(std::str::from_utf8(bytes).map_err(|_| invalid())?)
                    .map_err(|_| invalid())?;
                if address.authority() != &peer.authority || !address.tokens().is_empty() {
                    return Err(invalid());
                }
                let space = address
                    .space()
                    .and_then(crate::auth::space_digest)
                    .ok_or_else(invalid)?;
                let Some(Entity::Row(row)) = address.entity() else {
                    return Err(invalid());
                };
                (space, *row)
            }
            _ => return Err(invalid()),
        };
        let (instance, provider) = if space == live.core.space_id() {
            (
                row,
                validate_handle(live, peer, hash, plan, interface, row)?,
            )
        } else {
            if !peer.verified.covers(&space) {
                return Err(ReasonClass::NotFound.into());
            }
            let turn = live.source(space).ok_or_else(|| {
                // Another turn can hold the provider for a moment.
                if live.notes.busy_sources.borrow().contains(&space) {
                    ReasonClass::Unavailable
                } else {
                    ReasonClass::NotFound
                }
            })?;
            let target = turn.slot.live.as_deref().ok_or(ReasonClass::NotFound)?;
            let provider = validate_target(live, target, peer, hash, plan, interface, row)?;
            let address = ExternalInstance {
                space,
                instance: Id::from_bytes(row),
            };
            if !self.external.contains(&address) {
                self.external.push(address);
            }
            (*address.handle().as_bytes(), provider)
        };
        self.bindings.insert(
            input,
            Binding {
                source: Source::Instance(InstanceSource {
                    instance,
                    provider: provider.0,
                    consumer: hash.0,
                    input: input.0,
                    interface: interface.0,
                    label: 0,
                }),
                fields: Default::default(),
                allow_skip: false,
            },
        );
        Ok(true)
    }

    pub fn resolve(
        &mut self,
        live: &Live,
        peer: &Peer,
        plan: &ExecutablePlan,
        hash: PlanHash,
        input: InputId,
        value: &Value,
    ) -> Result<bool> {
        if self.instance(live, peer, plan, hash, input, value)? {
            return Ok(true);
        }
        let def = plan.inputs.get(&input).ok_or_else(invalid)?;
        match plan.types[def.ty.0 as usize] {
            // A fresh member collection has no scalar binding. The root
            // installer resolves its own descriptors separately.
            TypeDef::Reference {
                kind: RefKind::Members { .. },
            } => {
                self.empty_members.insert(input);
                if !matches!(value,Value::Array(items) if items.is_empty()) {
                    return Err(invalid());
                }
            }
            TypeDef::Reference {
                kind: RefKind::Collection { .. },
            }
            | TypeDef::Array { .. } => {
                let relation = if let TypeDef::Reference {
                    kind: RefKind::Collection { row_type },
                } = plan.types[def.ty.0 as usize]
                {
                    plan.relations
                        .iter()
                        .find_map(|(&id, r)| (r.row_type == row_type).then_some(id))
                        .ok_or_else(invalid)?
                } else {
                    let Some(&id) = self.defaulted.get(&input) else {
                        // A scalar binding to a collection slot would leave
                        // the instance unreadable. An empty list needs none: the
                        // slot starts without rows.
                        return match (collection_type(plan, def), value) {
                            (None, _) => Ok(false),
                            (Some(_), Value::Array(items)) if items.is_empty() => Ok(true),
                            _ => Err(invalid()),
                        };
                    };
                    self.derived.insert(input);
                    id
                };
                let rel = &plan.relations[&relation];
                let row_type = rel.row_type;
                if !self.derived.contains(&input)
                    || rel.scope != Scope::PerSpace
                    || !matches!(rel.kind, RowKind::Record)
                {
                    return Err(invalid());
                }
                // An instance handle in a collection slot selects that same
                // slot on an instance of this exact executable. Do not let
                // the caller choose a relation, reinterpret roles, or forward
                // another borrow as if it owned the underlying rows.
                if let Value::Ref(instance) = value {
                    if peer.session.acts_for
                        || !peer.verified.unrestricted()
                        || !peer.access(live).is_some_and(|role| role.can_read())
                        || !matches!(&def.kind, InputKind::Reference{writes,..} if writes.is_empty())
                        || rel.policies.authorship.is_some()
                        || rel.policies.represented_principal.is_some()
                        || rel.policies.authorized_writers.is_some()
                        || rel.fields.values().any(|field| {
                            field.floor.is_some()
                                || field.write_ceiling.is_some()
                                || field.ty.requires_integrity.is_some()
                                || !matches!(
                                    plan.types[field.ty.ty.0 as usize],
                                    TypeDef::String | TypeDef::Bool | TypeDef::Number
                                )
                        })
                    {
                        return Err(invalid());
                    }
                    let target = live
                        .instance_plan(peer, *instance, None)
                        .ok_or(ReasonClass::NotFound)?;
                    let owner = Id::from_bytes(*instance);
                    if target.hash != hash
                        || target.branch.is_some()
                        || target.ui.as_ref().is_some_and(Ui::configured)
                        || !live.core.store().read(|snapshot| {
                            Ok(snapshot.instance_label(owner)?.unwrap_or(0) == 0
                                && !snapshot.bindings(owner)?.contains_key(&input))
                        })?
                    {
                        return Err(invalid());
                    }
                    self.derived.remove(&input);
                    self.bindings.insert(
                        input,
                        Binding {
                            source: Source::Instance(InstanceSource {
                                instance: *instance,
                                consumer: hash.0,
                                provider: hash.0,
                                input: input.0,
                                interface: row_type.0,
                                label: 0,
                            }),
                            fields: Default::default(),
                            allow_skip: false,
                        },
                    );
                    return Ok(true);
                }
                let Value::Array(items) = value else {
                    return Err(invalid());
                };
                let mut rows = vec![];
                for item in items {
                    let Some(Value::Record(fields)) = item else {
                        return Err(invalid());
                    };
                    if fields
                        .keys()
                        .any(|id| !rel.fields.contains_key(&FieldId(*id)))
                    {
                        return Err(invalid());
                    }
                    let mut fields = fields.clone();
                    for (id, column) in &rel.fields {
                        if column.ty.requires_integrity.is_some() {
                            return Err(invalid());
                        }
                        if let Some(stored) = fields.get_mut(&id.0) {
                            if let TypeDef::Reference {
                                kind: RefKind::Instance { .. },
                            } = plan.types[column.ty.ty.0 as usize]
                            {
                                let Value::Ref(instance) = stored else {
                                    return Err(invalid());
                                };
                                // Each read of a stored reference checks the
                                // interface (XSPACE-37).
                                readable_target(live, peer, *instance)?;
                            } else if has_reference(stored) {
                                return Err(invalid());
                            } else {
                                *stored =
                                    stored_value(plan, column.ty.ty, stored).ok_or_else(invalid)?;
                            }
                        } else if let Some(c) = column.default {
                            let Constant::Value { value, .. } = &plan.constants[c.0 as usize]
                            else {
                                return Err(invalid());
                            };
                            let v = commonfabric_core_exec::eval::constant_datum(
                                value,
                                &LabelDictionary::new().public(),
                            );
                            fields.insert(
                                id.0,
                                client::encode_field(plan, column.ty.ty, &v)
                                    .map_err(|_| invalid())?,
                            );
                        } else if !column.ty.optional {
                            return Err(invalid());
                        }
                    }
                    rows.push(fields);
                }
                self.collections.insert(relation, rows);
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    /// A root installer can also supply rows. Reject two initializers
    /// for one relation, even when the explicit argument was empty.
    pub fn add_root_collections(
        &self,
        store: &mut Store,
        instance: Instance,
        plan: &ExecutablePlan,
        actor: PrincipalId,
        state: &mut InitialState,
    ) -> Result<()> {
        state.external.clone_from(&self.external);
        if !self.defaulted.keys().any(|id| self.derived.contains(id)) {
            return Ok(());
        }
        if state
            .rows
            .iter()
            .any(|(key, _)| self.collections.contains_key(&key.relation))
        {
            return Err(invalid());
        }
        state
            .rows
            .extend(self.prepare(store, instance, plan, actor)?.rows);
        Ok(())
    }

    /// Whether a root outside a home gets a directory collection. A SHARE-24
    /// root with scalar arguments or a shared state row does. A dedicated
    /// member-only row uses the root installer's private collection
    /// descriptor, as every row of a home does.
    pub fn directory_members(&self, plan: &ExecutablePlan) -> bool {
        let Some(input) = member_input(plan) else {
            return false;
        };
        !self.bindings.is_empty()
            || plan.relations.values().any(|relation| {
                relation.fields.len() > 1
                    && relation
                        .fields
                        .values()
                        .any(|field| field.ty.ty == plan.inputs[&input].ty)
            })
    }

    pub fn prepare(
        &self,
        store: &mut Store,
        instance: Instance,
        plan: &ExecutablePlan,
        actor: PrincipalId,
    ) -> Result<InitialState> {
        let identity = store.space_identity()?;
        let mut classes = LabelStore::open(store).map_err(refusal(ReasonClass::Invalid))?;
        let mut roles = roles(plan, &self.bindings, Some(&classes)).ok_or_else(invalid)?;
        if !roles.is_empty() {
            // The supplied value can be public even when the pattern protects
            // the list. Do not put those names in the initial label classes.
            let lock = store.read(|snapshot| plan_lock_in(snapshot, instance.plan))?;
            let lock = role_lock(plan, lock.as_deref());
            let places = role_places(plan, lock.as_ref(), &self.bindings);
            // A fixed audience is part of the collection input. An editable
            // role instead follows both lists, even when they diverge.
            for lender in lenders(plan, &self.bindings) {
                let bindings = store.read(|s| s.bindings(lender))?;
                let supplied = self::roles(plan, &bindings, Some(&classes)).ok_or_else(invalid)?;
                for (&input, place) in &places {
                    if roles.get(&input) != supplied.get(&input)
                        && !place.as_ref().is_some_and(|field| {
                            plan.handlers.values().any(|handler| {
                                may_write(plan, handler, |written| &written == field, false)
                            })
                        })
                    {
                        return Err(invalid());
                    }
                }
            }
            for (&input, place) in &places {
                if place.is_none() {
                    roles.insert(input, vec![]);
                }
            }
        }
        let mut users = BTreeSet::from([did(&actor.0)]);
        users.extend(roles.values().flatten().cloned());
        let mut kept = BTreeMap::new();
        for (&id, def) in &plan.policies {
            let shape = exec_core::audience(&lasting(def), &did(&actor.0), &roles);
            kept.insert(id, shape.map_err(|_| invalid())?);
        }
        let mut shapes: Vec<_> = kept.values().cloned().collect();
        for name in users {
            for def in plan.policies.values() {
                shapes.push(exec_core::audience(def, &name, &roles).map_err(|_| invalid())?);
            }
        }
        classes
            .write(store, |tx| {
                for label in shapes {
                    tx.intern_class(label)?;
                }
                Ok(())
            })
            .map_err(refusal(ReasonClass::Invalid))?;
        let mut policy = BrowserPolicy::default();
        bind_roster(plan, &roles, &mut policy, &classes, actor).ok_or_else(invalid)?;
        let mut stored = BTreeMap::new();
        for (id, label) in kept {
            let shape = label.try_into().map_err(|_| invalid())?;
            stored.insert(id, classes.find_class(&shape).ok_or_else(invalid)?);
        }
        // RULING-PENDING(IDENT-26) Collection inputs materialize as
        // rows. Preserve each declared restriction and add the floor to
        // both membership and values before their first publication.
        let mut raised = BTreeMap::new();
        if let Some(floor) = &self.floor
            && !self.collections.is_empty()
        {
            for class in stored.values().copied().chain([0]) {
                let shape = classes
                    .class_shape(class)
                    .and_then(bindings::portable)
                    .ok_or_else(invalid)?;
                let mut label = floor.clone();
                label.confidentiality.extend(shape.confidentiality);
                let id = classes.write(store, |tx| tx.intern_class(label))?;
                raised.insert(class, id);
            }
        }
        let stamp = |id| raised.get(&id).copied().unwrap_or(id);
        let declared = |id: PolicyId| stamp(stored[&id]);
        let mut rows = vec![];
        let mut seeded = vec![];
        for (&relation, seeds) in &self.collections {
            let key = RelationKey {
                lineage: instance.lineage,
                relation,
            };
            let indexes = store.indexes(key)?;
            let rel = &plan.relations[&relation];
            // The table can have the fields and the indexes of a later version.
            let layout = if store.read(|s| Ok(s.follows(key, rel)))? {
                None
            } else {
                let plans = crate::plans::verified::SpacePlans::default();
                let writer = (plan, instance.plan);
                let layout =
                    super::layout::Layout::load(&mut store.reader()?, Some(&plans), key, writer);
                Some(layout.map_err(AdminError::Refused)?)
            };
            let label = rel.policies.existence.map_or(stamp(0), declared);
            let mut field_labels = BTreeMap::new();
            for (&id, column) in &rel.fields {
                let floors = [rel.policies.declared_floor, column.floor];
                let floors = floors.into_iter().flatten();
                let mut declared = floors.map(declared).collect::<BTreeSet<_>>();
                if declared.is_empty() && self.floor.is_some() {
                    declared.insert(stamp(0));
                }
                if declared.is_empty() {
                    continue;
                }
                let mut shape = FactoredLabel::default();
                for class in declared {
                    shape = shape.join(classes.class_shape(class).ok_or_else(invalid)?);
                }
                let class = stored_class(store, &mut classes, &shape)?;
                field_labels.insert(id.0, class);
            }
            for (i, fields) in seeds.iter().enumerate() {
                let mut row = initial_occurrence(
                    &identity,
                    instance,
                    relation,
                    i as u64,
                    fields.clone(),
                    &indexes,
                    label,
                );
                row.field_labels.extend(&field_labels);
                let mut own = row.clone();
                let mut table = rel;
                if let Some(layout) = &layout {
                    table = layout
                        .fit(rel, &mut row, |_| None, &Default::default())
                        .map_err(AdminError::Refused)?;
                }
                for &index in &indexes {
                    let shape = row
                        .index_label(table, index, |id| classes.class_shape(id))
                        .ok_or_else(invalid)?;
                    let id = stored_class(store, &mut classes, &shape)?;
                    row.visibility.insert(index, id);
                }
                own.visibility.clone_from(&row.visibility);
                seeded.push(ConfirmedRow {
                    relation,
                    row: own.into(),
                });
                rows.push((key, row));
            }
        }
        let mut labels = LabelDictionary::new();
        let mut map = BTreeMap::new();
        let fields = rows.iter().flat_map(|(_, row)| row.field_labels.values());
        let used = policy.bindings.values().chain(stored.values());
        for &class in used.chain(raised.values()).chain(fields) {
            let shape = classes
                .class_shape(class)
                .and_then(bindings::portable)
                .ok_or_else(invalid)?;
            map.insert(class, labels.intern(shape).map_err(|_| invalid())?);
        }
        client::materialize(&policy, plan, seeded, &mut labels, &map).map_err(|_| invalid())?;
        Ok(InitialState {
            external: self.external.clone(),
            descriptor: None,
            members: member_input(plan).into_iter().collect(),
            rows,
        })
    }
}

/// Adds the readers that each of `places` declares through `actor`, who gives
/// the values of a new instance.
pub(super) fn keep_readers(
    store: &mut Store,
    plan: &ExecutablePlan,
    places: &BTreeMap<InputId, FieldUse>,
    bindings: &mut BTreeMap<InputId, Binding>,
    actor: PrincipalId,
) -> Result<()> {
    if places.is_empty() {
        return Ok(());
    }
    let mut classes = LabelStore::open(store).map_err(refusal(ReasonClass::Invalid))?;
    bind_readers(
        plan,
        places,
        bindings,
        actor,
        &mut classes,
        |classes, label| stored_class(store, classes, label),
    )
}

/// Applies the same readers while a creation is staged and when it commits.
pub(super) fn bind_readers(
    plan: &ExecutablePlan,
    places: &BTreeMap<InputId, FieldUse>,
    bindings: &mut BTreeMap<InputId, Binding>,
    actor: PrincipalId,
    classes: &mut LabelStore,
    mut intern: impl FnMut(&mut LabelStore, &FactoredLabel) -> Result<u32>,
) -> Result<()> {
    for (input, place) in places {
        let field = Some(place.field);
        let readers = stored_readers(plan, None, place.relation, field, actor, || {
            Ok(roles(plan, bindings, Some(classes)))
        })?;
        let class = match bindings.get_mut(input).map(|binding| &mut binding.source) {
            Some(Source::Value(value)) => &mut value.label,
            _ => continue,
        };
        let given = classes.class_shape(*class).ok_or_else(invalid)?;
        let mut confidentiality = given.confidentiality().to_vec();
        confidentiality.extend(readers.confidentiality);
        let label = commonfabric_core_kernel::Label {
            confidentiality,
            integrity: given.integrity().to_vec(),
        };
        let label = FactoredLabel::new(label, given.exchange_units().to_vec());
        let label = label.map_err(|_| invalid())?;
        *class = intern(classes, &label)?;
    }
    Ok(())
}

/// The class of a label, which the store gets if it has none.
fn stored_class(store: &mut Store, classes: &mut LabelStore, label: &FactoredLabel) -> Result<u32> {
    if let Some(class) = classes.find_class(label) {
        return Ok(class);
    }
    Ok(classes.write(store, |tx| tx.intern_class_shape(label))?)
}

/// The readers that a value keeps in a field, or a row if there is no `field`,
/// because `actor` stores it (LABEL-130). `space` binds the policies of a
/// module. `roles` is asked only for a place that declares such readers.
pub(crate) fn stored_readers(
    plan: &ExecutablePlan,
    space: Option<[u8; 32]>,
    relation: RelationId,
    field: Option<FieldId>,
    actor: PrincipalId,
    roles: impl FnOnce() -> commonfabric_core_store::binding::Result<
        Option<BTreeMap<InputId, Vec<String>>>,
    >,
) -> Result<commonfabric_core_kernel::Label> {
    let mut label = commonfabric_core_kernel::Label::default();
    let mut policies = plan.stored_readers(relation, field).peekable();
    if policies.peek().is_none() {
        return Ok(label);
    }
    let roles = roles()?.ok_or_else(invalid)?;
    let name = did(&actor.0);
    for policy in policies {
        let declared = &plan.policies[&policy];
        let audience = match space {
            Some(space) => exec_core::space_audience(plan, space, declared, &name, &roles),
            None => exec_core::audience(declared, &name, &roles),
        };
        let readers = audience.map_err(|_| invalid())?.confidentiality;
        label.confidentiality.extend(readers);
    }
    Ok(label)
}

fn parameters(plan: &ExecutablePlan) -> impl Iterator<Item = &AtomParameter> {
    policy_parameters(plan.policies.values())
}

fn policy_parameters<'a>(
    policies: impl Iterator<Item = &'a PolicyDef>,
) -> impl Iterator<Item = &'a AtomParameter> {
    policies
        .flat_map(|d| &d.confidentiality.clauses)
        .flat_map(|c| &c.alternatives)
        .flat_map(|a| &a.parameters)
}

/// The part of a policy that a row keeps from its creation. Who has a role can
/// change, and each read adds the readers that the role has then, so a clause that
/// names a role is left out. A clause that names the person who creates the row
/// stays whole, because a read puts its own reader in that place.
fn lasting(policy: &PolicyDef) -> PolicyDef {
    let mut policy = policy.clone();
    policy.confidentiality.clauses.retain(|clause| {
        let names = |wanted: fn(&AtomParameter) -> bool| {
            let mut parameters = clause.alternatives.iter().flat_map(|a| &a.parameters);
            parameters.any(wanted)
        };
        names(|p| matches!(p, AtomParameter::Context { .. }))
            || !names(|p| matches!(p, AtomParameter::Input { .. }))
    });
    policy
}

pub(super) fn uses_principal(plan: &ExecutablePlan) -> bool {
    plan.policies.values().any(names_reader)
}

/// Whether the readers of a policy depend on who reads.
pub(crate) fn names_reader(policy: &PolicyDef) -> bool {
    policy_parameters(std::iter::once(policy)).any(|p| {
        matches!(
            p,
            AtomParameter::Context {
                value: ContextValue::Principal
            }
        )
    })
}

pub(crate) fn uses_roles(plan: &ExecutablePlan) -> bool {
    plan.policies.values().any(names_role)
}

pub(crate) fn names_role(policy: &PolicyDef) -> bool {
    policy_parameters(std::iter::once(policy)).any(|p| matches!(p, AtomParameter::Input { .. }))
}

fn resolve_roles<'a>(
    parameters: impl Iterator<Item = &'a AtomParameter>,
    bindings: &BTreeMap<InputId, Binding>,
    references: &References,
    labels: Option<&LabelStore>,
) -> Option<BTreeMap<InputId, Vec<String>>> {
    let mut roles = BTreeMap::new();
    for p in parameters {
        let AtomParameter::Input { input } = p else {
            continue;
        };
        let names = binding_people(input, bindings, references, labels)?;
        roles.insert(*input, names);
    }
    Some(roles)
}

/// The people that each role names. A list can be empty. A missing or private
/// list has no resolution.
pub(crate) fn roles(
    plan: &ExecutablePlan,
    bindings: &BTreeMap<InputId, Binding>,
    labels: Option<&LabelStore>,
) -> Option<BTreeMap<InputId, Vec<String>>> {
    resolve_roles(parameters(plan), bindings, &References::new(), labels)
}

/// The people that each role names. There are none if not everyone may read who
/// has the role, so nobody reads what it protects. A name can have an author, as
/// one that a person chose in a page does.
pub(crate) fn roles_with_references(
    plan: &ExecutablePlan,
    bindings: &BTreeMap<InputId, Binding>,
    present: &Present,
    references: &References,
    labels: Option<&LabelStore>,
) -> BTreeMap<InputId, Vec<String>> {
    people(current_roles(
        parameters(plan),
        bindings,
        present,
        references,
        labels,
    ))
}

/// Who may read what each role protects.
pub(crate) fn people(roles: Roles) -> BTreeMap<InputId, Vec<String>> {
    let people = |(role, people): (_, Option<_>)| (role, people.unwrap_or_default());
    roles.into_iter().map(people).collect()
}

/// The people of each role. A role has `None` if it is not bound, if it has
/// expired, or if not everyone may read who has it. An instance that shows a
/// collection of another one has the people whom the role has in both.
pub(crate) type Roles = BTreeMap<InputId, Option<Vec<String>>>;

/// The fields that say who has a role in an instance: its own ones, and those of
/// another instance that an input is linked to.
pub(crate) fn role_fields(
    plan: &ExecutablePlan,
    lock: Option<&PlanLock>,
    bindings: &BTreeMap<InputId, Binding>,
    instance: [u8; 32],
) -> Vec<([u8; 32], FieldUse)> {
    let own = role_places(plan, lock, bindings).into_values().flatten();
    let own = own.map(|place| (instance, place));
    let linked = parameters(plan).filter_map(|parameter| {
        let AtomParameter::Input { input } = parameter else {
            return None;
        };
        let Source::Reference(edge) = &bindings.get(input)?.source else {
            return None;
        };
        let place = FieldUse {
            relation: RelationId(edge.relation),
            field: FieldId(edge.field),
        };
        Some((edge.instance, place))
    });
    own.chain(linked).collect()
}

/// Whether an event of this handler can change who has a role. `names_people` tells
/// whether a field of the handler's own instance is one of the [`role_fields`]. The
/// plan does not say which instance a call reaches, so a call always counts.
pub(crate) fn may_change_a_role(
    plan: &ExecutablePlan,
    handler: HandlerId,
    names_people: impl Fn(FieldUse) -> bool,
) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = vec![handler];
    while let Some(id) = pending.pop() {
        let Some(handler) = plan.handlers.get(&id).filter(|_| seen.insert(id)) else {
            continue;
        };
        for target in handler.effects.sends.iter() {
            let EventTarget::Handler { handler } = target else {
                return true;
            };
            pending.push(*handler);
        }
        if may_write(plan, handler, &names_people, true) {
            return true;
        }
    }
    false
}

/// Whether a handler can write one of these fields or remove its row.
/// An unresolved parameter can require a batch boundary, but it does not
/// declare that this handler edits a particular input.
fn may_write(
    plan: &ExecutablePlan,
    handler: &HandlerDef,
    chosen: impl Fn(FieldUse) -> bool,
    unresolved: bool,
) -> bool {
    let effects = &handler.effects;
    let removed = effects.removes.iter().any(|&relation| {
        let def = plan.relations.get(&relation);
        def.is_some_and(|def| {
            let mut fields = def.fields.keys();
            fields.any(|&field| chosen(FieldUse { relation, field }))
        })
    });
    // A handler gets a field of the instance as a parameter that it can write to.
    let passed = |parameter: &ParameterId| {
        let input = handler.state.get(parameter);
        let input = input.and_then(|input| plan.inputs.get(input));
        let Some(TypeDef::Reference {
            kind: RefKind::Writable { row_type, field },
        }) = input.and_then(|input| plan.types.get(input.ty.0 as usize))
        else {
            return unresolved;
        };
        plan.relations.iter().any(|(&relation, def)| {
            let field = *field;
            def.row_type == *row_type && chosen(FieldUse { relation, field })
        })
    };
    removed
        || effects.writes.iter().any(|place| chosen(place.clone()))
        || effects.writes_through_parameters.keys().any(passed)
}

/// The stored value of each input that names the people of a role, with its label
/// classes. An input without a stored value is left out and has the value of its
/// binding. `None` stands for an input whose field is not known, and it names
/// nobody.
type People = BTreeMap<InputId, Option<(Value, BTreeSet<u32>)>>;

/// What stored rows say now about who has the roles of an instance. A handler can
/// change the people of a role, and the binding keeps the ones that the instance
/// was given.
#[derive(Clone, Debug, Default)]
pub(crate) struct Present {
    values: People,

    /// The bindings and the stored values of the instances that lend this one a
    /// collection.
    lenders: BTreeMap<Id, (BTreeMap<InputId, Binding>, People)>,
}

impl Present {
    /// Each instance whose stored lists determine these roles, with the bindings
    /// that locate its own fields.
    pub(crate) fn sources<'a>(
        &'a self,
        instance: [u8; 32],
        bindings: &'a BTreeMap<InputId, Binding>,
    ) -> impl Iterator<Item = ([u8; 32], &'a BTreeMap<InputId, Binding>)> {
        self.lenders
            .iter()
            .map(|(id, (bindings, _))| (*id.as_bytes(), bindings))
            .chain([(instance, bindings)])
    }

    /// Reads them from the store. `lenders` are the instances that lend this one a
    /// collection, and they have the same pattern.
    pub fn stored(
        snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
        plan: &ExecutablePlan,
        lock: Option<&PlanLock>,
        instance: Id,
        bindings: &BTreeMap<InputId, Binding>,
        lenders: &BTreeSet<Id>,
    ) -> commonfabric_core_store::binding::Result<Self> {
        let mut present = Self {
            values: people_in(snapshot, plan, lock, instance, bindings)?,
            lenders: BTreeMap::new(),
        };
        for &lender in lenders {
            let bindings = snapshot.bindings(lender)?;
            let values = people_in(snapshot, plan, lock, lender, &bindings)?;
            present.lenders.insert(lender, (bindings, values));
        }
        Ok(present)
    }
}

/// Reads the stored values of one instance.
fn people_in(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    plan: &ExecutablePlan,
    lock: Option<&PlanLock>,
    instance: Id,
    bindings: &BTreeMap<InputId, Binding>,
) -> commonfabric_core_store::binding::Result<People> {
    let mut values = People::new();
    let relations = snapshot.relations();
    for (input, place) in role_places(plan, lock, bindings) {
        let Some(place) = place else {
            values.insert(input, None);
            continue;
        };
        let key = RelationKey {
            lineage: plan.header.lineage,
            relation: place.relation,
        };
        // A release can introduce a relation before it has any rows.
        if !relations.contains(&key) {
            continue;
        }
        // An instance has one shared row of a relation that holds inputs.
        let rows = snapshot.collection_ids(
            key,
            commonfabric_core_store::binding::RowScope::space(*instance.as_bytes()),
        )?;
        let row = rows.first().map(|id| snapshot.get(key, id)).transpose()?;
        let row = row.flatten().map(commonfabric_core_store::image::Row::from);
        if let Some(found) = row.and_then(|row| stored_people(&row, place.field)) {
            values.insert(input, Some(found));
        }
    }
    Ok(values)
}

/// The value of a field, with every label class that it has in its row.
fn stored_people(
    row: &commonfabric_core_store::image::Row,
    FieldId(field): FieldId,
) -> Option<(Value, BTreeSet<u32>)> {
    let value = row.fields.get(&field)?.clone();
    let own = row.field_labels.get(&field).copied();
    let own = own.unwrap_or(row.labels.derived);
    let (declared, existence) = (row.labels.declared, row.labels.existence);
    let classes = [own, declared, existence, row.labels.link];
    Some((value, classes.into()))
}

/// The instances of the same pattern that lend this one a collection. What a role
/// protects here is for the people whom the role has in all of them.
pub(crate) fn lenders(
    plan: &ExecutablePlan,
    bindings: &BTreeMap<InputId, Binding>,
) -> BTreeSet<Id> {
    let collection = |input: &InputId| {
        plan.inputs.get(input).is_some_and(|def| {
            matches!(
                plan.types[def.ty.0 as usize],
                TypeDef::Reference {
                    kind: RefKind::Collection { .. }
                }
            )
        })
    };
    let lender = |(input, binding): (&InputId, &Binding)| match &binding.source {
        Source::Instance(edge) if edge.consumer == edge.provider && collection(input) => {
            Some(Id::from_bytes(edge.instance))
        }
        _ => None,
    };
    if !uses_roles(plan) {
        return BTreeSet::new();
    }
    bindings.iter().filter_map(lender).collect()
}

/// Reads the lock once for the instance and the collections it borrows.
pub(crate) fn role_lock(plan: &ExecutablePlan, lock: Option<&[u8]>) -> Option<PlanLock> {
    stored_lock(lock.filter(|_| uses_roles(plan)))
}

pub(super) fn stored_lock(bytes: Option<&[u8]>) -> Option<PlanLock> {
    PlanLock::parse(std::str::from_utf8(bytes?).ok()?).ok()
}

/// The stored fields that say who has a role. An unknown, private, per-person or
/// per-session field cannot supply a shared list.
fn role_places(
    plan: &ExecutablePlan,
    lock: Option<&PlanLock>,
    bindings: &BTreeMap<InputId, Binding>,
) -> BTreeMap<InputId, Option<FieldUse>> {
    let mut used = BTreeSet::new();
    for parameter in parameters(plan) {
        if let AtomParameter::Input { input } = parameter {
            used.insert(*input);
        }
    }
    places_for(plan, lock, bindings, used)
}

/// A retained rule still depends on the current visibility of its list,
/// even when no policy of the current plan uses the list as a role.
pub(super) fn keep_visible_roles(
    plan: &ExecutablePlan,
    lock: Option<&PlanLock>,
    bindings: &BTreeMap<InputId, Binding>,
    roles: &mut Roles,
) {
    let retained = roles
        .keys()
        .filter(|id| plan.inputs.contains_key(id))
        .copied()
        .collect();
    for (input, place) in places_for(plan, lock, bindings, retained) {
        if place.is_none() {
            roles.insert(input, None);
        }
    }
}

fn places_for(
    plan: &ExecutablePlan,
    lock: Option<&PlanLock>,
    bindings: &BTreeMap<InputId, Binding>,
    used: BTreeSet<InputId>,
) -> BTreeMap<InputId, Option<FieldUse>> {
    if used.is_empty() {
        return BTreeMap::new();
    }
    let Some(places) = lock.and_then(|lock| input_columns(plan, lock, bindings)) else {
        return used.into_iter().map(|input| (input, None)).collect();
    };
    let shared = |place: &FieldUse| {
        plan.relations[&place.relation].scope == Scope::PerSpace
            && !plan.interface.field_scopes.contains_key(place)
    };
    used.into_iter()
        .map(|input| {
            let place = places.get(&input).filter(|place| {
                shared(place) && reader_rules(plan, Some(place)).is_some_and(public_rules)
            });
            (input, place.cloned())
        })
        .collect()
}

/// The addresses of the rows that hold [`role_places`]. A row can have either of
/// two, and it need not exist yet.
pub(crate) fn role_rows(
    plan: &ExecutablePlan,
    lock: Option<&PlanLock>,
    bindings: &BTreeMap<InputId, Binding>,
    instance: [u8; 32],
    identity: &SpaceIdentity,
) -> Vec<(RelationId, [u8; 32])> {
    let owner = Id::from_bytes(instance);
    let places = role_places(plan, lock, bindings).into_values();
    places
        .flatten()
        .flat_map(|FieldUse { relation, .. }| {
            let state =
                exec_core::install::space_state(identity, owner, plan.header.lineage, relation);
            [client::session_key(instance, relation, 0).id, state]
                .map(|id| (relation, *id.as_bytes()))
        })
        .collect()
}

fn current_roles<'a>(
    parameters: impl Iterator<Item = &'a AtomParameter>,
    bindings: &BTreeMap<InputId, Binding>,
    present: &Present,
    references: &References,
    labels: Option<&LabelStore>,
) -> Roles {
    let none = References::new();
    let people = |input: &InputId| {
        let mut people = role_people(input, bindings, &present.values, references, labels)?;
        for (bindings, values) in present.lenders.values() {
            let theirs = role_people(input, bindings, values, &none, labels)?;
            people.retain(|name| theirs.contains(name));
        }
        Some(people)
    };
    let roles = parameters.filter_map(|parameter| match parameter {
        AtomParameter::Input { input } => Some((*input, people(input))),
        _ => None,
    });
    roles.collect()
}

/// A linked role follows its source. For a value input, a stored list
/// supersedes the binding even when the list has no readers.
fn role_people(
    input: &InputId,
    bindings: &BTreeMap<InputId, Binding>,
    present: &People,
    references: &References,
    labels: Option<&LabelStore>,
) -> Option<Vec<String>> {
    if let Some(stored) = present.get(input) {
        let (value, classes) = stored.as_ref()?;
        if let Some(binding) = bindings.get(input)
            && !matches!(binding.source, Source::Value(_))
        {
            return binding_people(input, bindings, references, labels);
        }
        let public = |&class| labels.map_or(class == 0, |labels| labels.is_public(class));
        return classes.iter().all(public).then(|| principal_names(value))?;
    }
    binding_people(input, bindings, references, labels)
}

/// The rules that a plan declares about the readers of a stored field, which can be
/// the source of an input.
pub(crate) fn reader_rules<'a>(
    plan: &'a ExecutablePlan,
    column: Option<&FieldUse>,
) -> Option<Vec<&'a PolicyDef>> {
    if plan.policies.is_empty() {
        return Some(vec![]);
    }
    let column = column?;
    let relation = plan.relations.get(&column.relation)?;
    let field = relation.fields.get(&column.field)?;
    let rules = relation.reader_rules(Some(field));
    rules.map(|id| plan.policies.get(&id)).collect()
}

/// Whether the declared labels let the server name the people of a role
/// without relying on a particular viewer or on another role.
fn public_rules<'a>(rules: impl IntoIterator<Item = &'a PolicyDef>) -> bool {
    rules.into_iter().all(|rule| {
        exec_core::audience(rule, "", &BTreeMap::new())
            .ok()
            .and_then(|label| FactoredLabel::try_from(label).ok())
            .is_some_and(|label| label.is_public())
    })
}

/// Whether no role that these policies use has expired at `time`. A role that
/// is a field of another row ends with that row.
pub(crate) fn current(policies: &[&PolicyDef], references: &References, time: u64) -> bool {
    policy_parameters(policies.iter().copied()).all(|parameter| match parameter {
        AtomParameter::Input { input } => references
            .get(input)
            .and_then(|role| role.expiry)
            .is_none_or(|end| end >= time as i64),
        _ => true,
    })
}

/// The members at this snapshot of the roles that these policies use.
/// `plan` returns the plan of an instance that supplies one, as in [`reference`].
pub(crate) fn policy_roles(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    labels: &mut LabelStore,
    policies: &[&PolicyDef],
    bindings: &BTreeMap<InputId, Binding>,
    present: &Present,
    plan: impl Fn(PlanHash) -> commonfabric_core_store::binding::Result<Option<Declared>>,
    depends: impl FnMut([u8; 32]),
) -> commonfabric_core_store::binding::Result<Roles> {
    let roles = roles_until(snapshot, labels, policies, bindings, present, plan, depends)?;
    Ok(roles.0)
}

/// [`policy_roles`] and the last second of each role that is linked to a row that
/// expires.
fn roles_until(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    labels: &mut LabelStore,
    policies: &[&PolicyDef],
    bindings: &BTreeMap<InputId, Binding>,
    present: &Present,
    plan: impl Fn(PlanHash) -> commonfabric_core_store::binding::Result<Option<Declared>>,
    mut depends: impl FnMut([u8; 32]),
) -> commonfabric_core_store::binding::Result<(Roles, BTreeMap<InputId, i64>)> {
    let used = || policy_parameters(policies.iter().copied());
    let mut references = References::new();
    for parameter in used() {
        let AtomParameter::Input { input } = parameter else {
            continue;
        };
        if let Some(binding) = bindings.get(input)
            && let Source::Reference(edge) = &binding.source
        {
            depends(edge.instance);
            // Nobody has a role from an instance that was removed, although the store
            // keeps its rows.
            if snapshot.removed_instance(Id::from_bytes(edge.instance))? {
                continue;
            }
            if let Some(role) = reference(snapshot, labels, binding, &plan, |_| true)? {
                for lender in &role.role_lenders {
                    depends(*lender.as_bytes());
                }
                references.insert(*input, role);
            }
        }
    }
    let now = (crate::lifecycle::now() / 1000) as i64;
    references.retain(|_, role| role.expiry.is_none_or(|end| end >= now));
    let ends = references.iter();
    let ends = ends.filter_map(|(&input, role)| Some((input, role.expiry?)));
    let ends = ends.collect();
    let labels = Some(&*labels);
    let roles = current_roles(used(), bindings, present, &references, labels);
    Ok((roles, ends))
}

/// The people who have the roles that `rules` name in an instance, as its stored lists
/// and bindings say at this snapshot, and the last second of each role that expires.
/// `plan` is the instance's own plan or an earlier one, and its hash finds the lock that
/// names the lists.
pub(crate) fn instance_roles(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    labels: &mut LabelStore,
    (instance, bindings): (Id, &BTreeMap<InputId, Binding>),
    (hash, plan): (PlanHash, &ExecutablePlan),
    rules: &[&PolicyDef],
    plan_of: impl Fn(PlanHash) -> commonfabric_core_store::binding::Result<Option<Declared>>,
    mut depends: impl FnMut([u8; 32]),
) -> commonfabric_core_store::binding::Result<(Roles, BTreeMap<InputId, i64>)> {
    let lenders = lenders(plan, bindings);
    for lender in &lenders {
        depends(*lender.as_bytes());
    }
    let lock = role_lock(plan, plan_lock_in(snapshot, hash)?.as_deref());
    let present = Present::stored(snapshot, plan, lock.as_ref(), instance, bindings, &lenders)?;
    roles_until(
        snapshot, labels, rules, bindings, &present, plan_of, depends,
    )
}

/// The people named by the binding of one role.
fn binding_people(
    input: &InputId,
    bindings: &BTreeMap<InputId, Binding>,
    references: &References,
    labels: Option<&LabelStore>,
) -> Option<Vec<String>> {
    let public = |class| labels.map_or(class == 0, |labels| labels.is_public(class));
    let bound = bindings.get(input).map(|binding| &binding.source);
    let value = match bound {
        Some(Source::Reference(_)) => {
            let reference = references.get(input)?;
            if !reference.is_public() {
                return None;
            }
            &reference.value
        }
        Some(Source::Value(v)) if public(v.label) => &v.value,
        _ => return None,
    };
    principal_names(value)
}

/// A role input can name one person or a list, including an empty one.
fn principal_names(value: &Value) -> Option<Vec<String>> {
    let principal = |v: &Value| {
        commonfabric_core_exec::space_instance::binding_principal(v).map(|did| did.to_string())
    };
    match value {
        Value::Array(items) => items.iter().map(|v| principal(v.as_ref()?)).collect(),
        v => Some(vec![principal(v)?]),
    }
}

pub(crate) type References = BTreeMap<InputId, Reference>;

/// A value that an input takes from a field of another instance, with everything
/// that decides who may read it.
#[derive(Clone)]
pub(crate) struct Reference {
    value: Value,

    /// The stored labels of the link, the instance, the row and the value. They
    /// include bound deadlines and can cross dictionaries.
    stored: FactoredLabel,

    /// What the provider's plan declares, and who has the roles that it names.
    rules: Vec<PolicyDef>,
    pub roles: BTreeMap<InputId, Vec<String>>,

    /// The other instances whose lists determine the provider's roles.
    pub role_lenders: BTreeSet<Id>,

    /// The rows that determine those roles, including the lenders' rows.
    pub role_rows: Vec<[u8; 32]>,

    /// The evidence that the field's type requires, and what the value has.
    required: Option<IntegrityExpr>,
    evidence: FactoredLabel,
    position: MemoPosition,

    pub expiry: Option<i64>,
}

/// The first linked row whose expiry can change the result of a read.
pub(crate) fn reference_expiry(references: &References, time: u64) -> ProviderExpiry {
    let mut expiry = ProviderExpiry::default();
    for reference in references.values() {
        expiry.include(ProviderExpiry::row(reference.expiry, time));
    }
    expiry
}

impl Reference {
    /// The label that the value has for one reader, because a rule can name the
    /// person who reads (LABEL-72). Gives nothing if the value lacks evidence that
    /// its type requires for this reader.
    pub fn label(&self, reader: &str) -> Option<FactoredLabel> {
        if !self.has_evidence(reader) {
            return None;
        }
        let mut label = Label {
            confidentiality: self.stored.confidentiality().to_vec(),
            integrity: self.stored.integrity().to_vec(),
        };
        for rule in &self.rules {
            let readers = exec_core::audience(rule, reader, &self.roles).ok()?;
            label.confidentiality.extend(readers.confidentiality);
        }
        label.try_into().ok()
    }

    /// Withholds the value from every reader of this snapshot, under a label that
    /// nobody satisfies.
    pub fn withhold(&mut self) -> Option<()> {
        self.stored = nobody().try_into().ok()?;
        self.rules.clear();
        self.required = None;
        Some(())
    }

    pub fn expired(&self, time: u64) -> bool {
        self.expiry.is_some_and(|t| t < time as i64)
    }

    pub fn readable(
        &self,
        reader: &str,
        admits: impl Fn(&FactoredLabel) -> bool,
        time: u64,
    ) -> bool {
        !self.expired(time) && self.label(reader).is_some_and(|l| admits(&l))
    }

    fn has_evidence(&self, reader: &str) -> bool {
        let Some(required) = &self.required else {
            return true;
        };
        let Ok(floor) = commonfabric_core_exec::cfc::integrity_floor(required, reader) else {
            return false;
        };
        let nobody = make_principal(0, &[]);
        let requirement = Clearance::new(&nobody, &floor, self.position, None);
        !floor.is_empty() && requirement.allows(&self.evidence)
    }

    /// Whether everyone may read the value.
    fn is_public(&self) -> bool {
        // Nobody has the empty name, so evidence that has to name the reader is
        // missing here.
        self.has_evidence("") && self.stored.is_public() && public_rules(&self.rules)
    }
}

/// Resolves the source at the reader's snapshot. `plan` returns the plan that the
/// source instance runs. It is asked for every link, so it should not decode one.
pub(crate) fn reference(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    labels: &mut LabelStore,
    binding: &Binding,
    plan: impl Fn(PlanHash) -> commonfabric_core_store::binding::Result<Option<Declared>>,
    live: impl Fn(Id) -> bool,
) -> commonfabric_core_store::binding::Result<Option<Reference>> {
    use commonfabric_core_store::labels::LabelPosition;
    let Source::Reference(edge) = &binding.source else {
        return Ok(None);
    };
    let source = Id::from_bytes(edge.instance);
    if edge.writable || !live(source) || binding.fields.values().any(|f| *f != edge.field) {
        return Ok(None);
    }
    let Some(src) = snapshot.instance(source)? else {
        return Ok(None);
    };
    let key = RelationKey {
        lineage: src.lineage,
        relation: RelationId(edge.relation),
    };
    let Some(stored) = snapshot.get(key, &edge.row)? else {
        return Ok(None);
    };
    if stored.owner != edge.instance
        || stored.partition != 0
        || stored.reference_labels.contains_key(&edge.field)
    {
        return Ok(None);
    }
    let column = FieldUse {
        relation: key.relation,
        field: FieldId(edge.field),
    };
    let Some(plan) = plan(src.plan)? else {
        return Ok(None);
    };
    let Some(rules) = reader_rules(&plan, Some(&column)) else {
        return Ok(None);
    };
    let rules: Vec<PolicyDef> = rules.into_iter().cloned().collect();
    let names_role = |p: &AtomParameter| matches!(p, AtomParameter::Input { .. });
    let (bindings, present, role_lenders, role_rows) =
        if policy_parameters(rules.iter()).any(names_role) {
            let bindings = snapshot.bindings(source)?;
            let lock = plan_lock_in(snapshot, src.plan)?;
            let lock = role_lock(&plan, lock.as_deref());
            let lock = lock.as_ref();
            let lenders = lenders(&plan, &bindings);
            let present = Present::stored(snapshot, &plan, lock, source, &bindings, &lenders)?;
            let identity = snapshot.space_identity()?;
            let rows = present
                .sources(*source.as_bytes(), &bindings)
                .flat_map(|(id, bindings)| role_rows(&plan, lock, bindings, id, &identity))
                .map(|(_, id)| id)
                .collect();
            (bindings, present, lenders, rows)
        } else {
            Default::default()
        };
    let instance = snapshot.instance_label(source)?.unwrap_or(0);
    Ok((|| {
        let (value, own) = if plan.interface.field_scopes.contains_key(&column) {
            // A link gives every reader the same value. A personal or session
            // value belongs only to its owner, so the link reads the default.
            let field = plan
                .relations
                .get(&column.relation)?
                .fields
                .get(&column.field)?;
            (
                columns::default(&plan, field).ok()?,
                labels.dictionary().public(),
            )
        } else {
            let field = if stored.field_labels.contains_key(&edge.field) {
                LabelPosition::Field(edge.field)
            } else {
                LabelPosition::RowDerived
            };
            let own = labels.row_label(snapshot, key, &stored, field).ok()?;
            (stored.fields.get(&edge.field)?.clone(), own)
        };
        if value == columns::ABSENT || has_reference(&value) {
            return None;
        }
        let link = labels.label(edge.label)?.clone();
        let mut label = labels.join(&link, &labels.label(instance)?.clone()).ok()?;
        for position in [
            LabelPosition::RowDeclared,
            LabelPosition::RowExistence,
            LabelPosition::RowLink,
        ] {
            let part = labels.row_label(snapshot, key, &stored, position).ok()?;
            label = labels.join(&label, &part).ok()?;
        }
        let label = labels.passed_on(&own, &label).ok()?;
        let evidence = Label {
            confidentiality: vec![],
            integrity: labels.dictionary().resolve(&own).ok()?.integrity().to_vec(),
        };
        let label = labels.dictionary().resolve(&label).ok()?.clone();
        if !label.exchange_units().is_empty() {
            return None;
        }
        let requirement = plan.relations[&column.relation].fields[&column.field]
            .ty
            .requires_integrity;
        let required = match requirement {
            Some(id) => Some(plan.policies.get(&id)?.integrity.clone()),
            None => None,
        };
        Some(Reference {
            value,
            stored: label,
            roles: people(current_roles(
                policy_parameters(rules.iter()),
                &bindings,
                &present,
                &References::new(),
                Some(labels),
            )),
            rules,
            role_lenders,
            role_rows,
            required,
            evidence: evidence.try_into().ok()?,
            position: labels.position(),
            expiry: stored.expiry.map(|t| t.0),
        })
    })())
}

/// An external field supersedes the singleton value in the reader's world.
/// Its joined label belongs to this snapshot and may have no durable class.
pub(crate) fn apply_references(
    plan: &ExecutablePlan,
    references: &References,
    reader: &str,
    world: &mut World,
    labels: &mut LabelDictionary,
) -> Option<()> {
    for (input, reference) in references {
        let (row, field) = world.inputs.get(input)?;
        let ty = plan.relations.get(&row.relation)?.fields.get(field)?.ty.ty;
        let label = labels.intern(reference.label(reader)?).ok()?;
        let value = client::decode_field(plan, ty, reference.value.clone(), &label).ok()?;
        world.rows.get_mut(row)?.fields.insert(*field, value);
    }
    Some(())
}

/// A bound value in this column keeps its readers when bind_columns
/// puts it in the singleton row (LABEL-130).
pub(crate) fn keeps_readers(plan: &ExecutablePlan, column: Option<&FieldUse>) -> bool {
    column.is_some_and(|place| {
        plan.stored_readers(place.relation, Some(place.field))
            .next()
            .is_some()
    })
}

pub(crate) fn readable(
    binding: &Binding,
    labels: &LabelStore,
    admits: impl Fn(&FactoredLabel) -> bool,
    keeps_readers: impl FnOnce() -> bool,
) -> Option<()> {
    let class = match &binding.source {
        Source::Value(value) => value.label,
        Source::Instance(edge) => edge.label,
        Source::Verb(edge) => edge.target.label,
        _ => return None,
    };
    let label = labels.dictionary().resolve(labels.label(class)?).ok()?;
    // A private value with its own readers withholds just that field.
    // A reference to a target still needs its reader here.
    (admits(label) || matches!(binding.source, Source::Value(_)) && keeps_readers()).then_some(())
}

pub(crate) fn bind_roster(
    plan: &ExecutablePlan,
    roles: &BTreeMap<InputId, Vec<String>>,
    policy: &mut BrowserPolicy,
    store: &LabelStore,
    actor: PrincipalId,
) -> Option<()> {
    let name = did(&actor.0);
    for (&id, def) in &plan.policies {
        let shape = exec_core::audience(def, &name, roles).ok()?;
        let class = store.find_class(&shape.try_into().ok()?)?;
        policy.bindings.insert(id, class);
        let floor = commonfabric_core_exec::cfc::integrity_floor(&def.integrity, &name).ok()?;
        if !floor.is_empty() {
            policy.floors.insert(id, floor);
        }
    }
    Some(())
}

/// The instance that owns a list which another instance reads.
pub(crate) struct Lender {
    pub instance: [u8; 32],
    /// The instances that passed the list on, from the reader's supplier to the owner.
    pub suppliers: Vec<[u8; 32]>,
}

/// The input through which an instance can get the rows of `relation`, if it is bound.
fn collection_input(
    plan: &ExecutablePlan,
    relation: RelationId,
    bindings: &BTreeMap<InputId, Binding>,
) -> commonfabric_core_store::binding::Result<Option<InputId>> {
    use commonfabric_core_store::binding::Error::Format;
    // Linked plans share relation and field numbers, but not row type numbers.
    let rows = plan
        .relations
        .get(&relation)
        .ok_or(Format("the supplier has no such list"))?
        .row_type;
    let input = |(&input, slot): (&InputId, &InputDef)| {
        let collection = TypeDef::Reference {
            kind: RefKind::Collection { row_type: rows },
        };
        (plan.types[slot.ty.0 as usize] == collection && bindings.contains_key(&input))
            .then_some(input)
    };
    let mut matches = plan.inputs.iter().filter_map(input);
    let found = matches.next();
    if matches.next().is_some() {
        return Err(Format("more than one input supplies the list"));
    }
    Ok(found)
}

/// The lists that an instance with these bindings reads from another one. It reads the
/// bindings only where the plan has an input for a list.
pub(super) fn lent_lists(
    plan: &ExecutablePlan,
    bindings: impl FnOnce() -> commonfabric_core_store::binding::Result<BTreeMap<InputId, Binding>>,
) -> Vec<RelationId> {
    let list = |slot: &InputDef| {
        let ty = &plan.types[slot.ty.0 as usize];
        matches!(
            ty,
            TypeDef::Reference {
                kind: RefKind::Collection { .. }
            }
        )
    };
    if !plan.inputs.values().any(list) {
        return Vec::new();
    }
    let Ok(bindings) = bindings() else {
        return Vec::new();
    };
    let relations = plan.relations.keys().copied();
    relations
        .filter(|&relation| !matches!(collection_input(plan, relation, &bindings), Ok(None)))
        .collect()
}

/// A clause about readers that names a role: the people who have the role, and the other
/// alternatives.
type RoleClause = (BTreeSet<String>, Vec<PolicyAtom>);

/// One of the instances that show the rows of a list.
struct Shows<'a> {
    present: Present,
    plan: &'a ExecutablePlan,
    bindings: &'a BTreeMap<InputId, Binding>,
}

impl Shows<'_> {
    /// The rules about the readers of a field of a list, or of its rows.
    fn rules(&self, relation: RelationId, field: Option<FieldId>) -> Option<Vec<&PolicyDef>> {
        let relation = self.plan.relations.get(&relation)?;
        let rules = match field {
            Some(field) => [relation.fields.get(&field)?.floor, None],
            None => [
                relation.policies.existence,
                relation.policies.declared_floor,
            ],
        };
        let rules = rules.iter().flatten();
        Some(rules.map(|id| &self.plan.policies[id]).collect())
    }

    /// The clauses of these rules that name a role. A role with no members gives an
    /// empty set. A missing, private or expired binding gives `None`. `all` keeps the
    /// classes of the whole space for the next call.
    fn role_clauses(
        &self,
        rules: &[&PolicyDef],
        snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
        (labels, all): (Option<&LabelStore>, &mut Option<LabelStore>),
        suppliers: &mut Vec<[u8; 32]>,
        plan_of: impl Fn(PlanHash) -> commonfabric_core_store::binding::Result<Option<Declared>>,
    ) -> commonfabric_core_store::binding::Result<Option<Vec<RoleClause>>> {
        let input = |atom: &PolicyAtom| match atom.parameters.as_slice() {
            [AtomParameter::Input { input }] => Some(*input),
            _ => None,
        };
        let used = || policy_parameters(rules.iter().copied());
        let linked = |parameter: &AtomParameter| {
            matches!(parameter, AtomParameter::Input { input }
                if self.bindings.get(input).is_some_and(|b| matches!(b.source, Source::Reference(_))))
        };
        let roles = if used().any(linked) {
            // The caller reads with the classes of one person. The people of a role that
            // another instance keeps can need classes that are not among them.
            let classes = match all {
                Some(classes) => classes,
                None => all.insert(LabelStore::load(snapshot).map_err(|_| {
                    commonfabric_core_store::binding::Error::Format("its labels cannot be read")
                })?),
            };
            policy_roles(
                snapshot,
                classes,
                rules,
                self.bindings,
                &self.present,
                plan_of,
                |id| suppliers.push(id),
            )?
        } else {
            current_roles(
                used(),
                self.bindings,
                &self.present,
                &References::new(),
                labels,
            )
        };
        if roles.values().any(Option::is_none) {
            return Ok(None);
        }
        let roles = people(roles);
        let clauses = rules
            .iter()
            .flat_map(|rule| &rule.confidentiality.clauses)
            .filter(|clause| clause.alternatives.iter().any(|atom| input(atom).is_some()))
            .map(|clause| {
                let mut people = BTreeSet::new();
                let mut others = Vec::new();
                for atom in &clause.alternatives {
                    match input(atom).and_then(|input| roles.get(&input)) {
                        Some(names) => people.extend(names.iter().cloned()),
                        None => others.push(atom.clone()),
                    }
                }
                (people, others)
            });
        Ok(Some(clauses.collect()))
    }

    /// Whether this instance shows a list of `owner` to nobody whom the owner's roles
    /// exclude. Each instance has its own people for a role, and a page shows a row by the
    /// declaration of its own plan. So for each role clause of the owner, that plan has to
    /// state one that admits the same people or fewer (LABEL-46). A later plan of the
    /// owner can have fields that this plan does not know, and does not show.
    fn keeps_readers(
        &self,
        relation: RelationId,
        owner: &Shows,
        suppliers: &mut Vec<[u8; 32]>,
        snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
        labels: Option<&LabelStore>,
        plan_of: impl Fn(PlanHash) -> commonfabric_core_store::binding::Result<Option<Declared>>,
    ) -> commonfabric_core_store::binding::Result<bool> {
        let Some(list) = owner.plan.relations.get(&relation) else {
            return Ok(false);
        };
        let fields = list.fields.keys().copied().map(Some);
        let mut all = None;
        for field in fields.chain([None]) {
            let (Some(rules), Some(own)) =
                (owner.rules(relation, field), self.rules(relation, field))
            else {
                continue;
            };
            let known = (labels, &mut all);
            let Some(required) =
                owner.role_clauses(&rules, snapshot, known, suppliers, &plan_of)?
            else {
                return Ok(false);
            };
            if required.is_empty() {
                continue;
            }
            let known = (labels, &mut all);
            let Some(stated) = self.role_clauses(&own, snapshot, known, suppliers, &plan_of)?
            else {
                return Ok(false);
            };
            let kept = required.iter().all(|(people, others)| {
                stated.iter().any(|(some, rest)| {
                    some.is_subset(people) && rest.iter().all(|atom| others.contains(atom))
                })
            });
            if !kept {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Follows a list to the instance that owns it, through every instance that passed it
/// on, and takes its binding out of `bindings`. `plan_of` returns the plan of an
/// instance on the way. A `Format` error says why the list is not available.
pub(crate) fn collection_owner(
    snapshot: &commonfabric_core_store::binding::Snapshot<'_>,
    (reader, hash, plan, sources): (Id, PlanHash, &ExecutablePlan, &BTreeSet<Id>),
    relation: RelationId,
    bindings: &mut BTreeMap<InputId, Binding>,
    labels: Option<&LabelStore>,
    plan_of: impl Fn(PlanHash) -> commonfabric_core_store::binding::Result<Option<Declared>>,
    live: impl Fn(Id) -> bool,
) -> commonfabric_core_store::binding::Result<Option<Lender>> {
    use commonfabric_core_store::binding::Error::Format;
    let Some(input) = collection_input(plan, relation, bindings)? else {
        return Ok(None);
    };
    if plan.relations[&relation].scope != Scope::PerSpace {
        return Err(Format("the space does not share it"));
    }
    let mut binding = bindings.remove(&input);
    let mut rows = plan.relations[&relation].row_type;
    let mut suppliers = Vec::new();
    while let Some(next) = binding.take() {
        let Source::Instance(edge) = next.source else {
            return Err(Format("it is not bound to an instance"));
        };
        let source = Id::from_bytes(edge.instance);
        // The rows do not carry the label of an instance or of a link yet.
        let labeled = edge.label != 0
            || edge.consumer == edge.provider && snapshot.instance_label(source)?.unwrap_or(0) != 0;
        if labeled {
            return Err(Format("an instance on the way to it has a label"));
        }
        if edge.interface != rows.0 || !live(source) || suppliers.contains(&edge.instance) {
            return Err(Format("an instance on the way to it is missing"));
        }
        suppliers.push(edge.instance);
        let mut bound = snapshot.bindings(source)?;
        let lent = |b: &Binding| matches!(b.source, Source::Instance(_));
        if !bound.values().any(lent) {
            break;
        }
        let supplier = match snapshot.instance(source)? {
            Some(row) => plan_of(row.plan)?,
            None => None,
        };
        let Some(supplier) = supplier else {
            // Its own rules must withhold the list if it cannot be read.
            break;
        };
        if let Some(input) = collection_input(&supplier, relation, &bound)? {
            rows = supplier.relations[&relation].row_type;
            binding = bound.remove(&input);
        }
    }
    let instance = *suppliers
        .last()
        .ok_or(Format("it is not bound to an instance"))?;
    let source = Id::from_bytes(instance);
    let row = snapshot
        .instance(source)?
        .ok_or(Format("the instance that owns it is missing"))?;
    let Some(owner) = plan_of(row.plan)? else {
        // The directory applies `OwnerReaders` to this instance. When it
        // cannot read the declaration, only this list is withheld.
        return Ok(Some(Lender {
            instance,
            suppliers,
        }));
    };
    if uses_roles(&owner) {
        let bound = snapshot.bindings(source)?;
        // The people of a role can change where another instance keeps them.
        suppliers.extend(bound.values().filter_map(|binding| match &binding.source {
            Source::Reference(link) => Some(link.instance),
            _ => None,
        }));
        // An editable role names the people on its stored list now. For
        // instances of the same pattern it includes only people on both lists.
        let lock = plan_lock_in(snapshot, hash)?;
        let lock = role_lock(plan, lock.as_deref());
        let reader = Shows {
            present: Present::stored(snapshot, plan, lock.as_ref(), reader, bindings, sources)?,
            plan,
            bindings,
        };
        let lock = plan_lock_in(snapshot, row.plan)?;
        let lock = role_lock(&owner, lock.as_deref());
        let sources = lenders(&owner, &bound);
        suppliers.extend(sources.iter().map(|id| *id.as_bytes()));
        let owner = Shows {
            present: Present::stored(snapshot, &owner, lock.as_ref(), source, &bound, &sources)?,
            plan: &owner,
            bindings: &bound,
        };
        if !reader.keeps_readers(relation, &owner, &mut suppliers, snapshot, labels, &plan_of)? {
            return Err(Format("its owner names a role that has other people here"));
        }
    }
    Ok(Some(Lender {
        instance,
        suppliers,
    }))
}

/// Gives every collection input its handle, and every text input its history.
pub fn attach(plan: &ExecutablePlan, policy: &BrowserPolicy, world: &mut World) -> Option<()> {
    for (&input, def) in &plan.inputs {
        if let TypeDef::Reference {
            kind: RefKind::Collection { row_type },
        } = plan.types[def.ty.0 as usize]
        {
            let (&relation, rel) = plan
                .relations
                .iter()
                .find(|(_, r)| r.row_type == row_type)?;
            let key = client::session_key(policy.instance, RelationId(row_type.0), input.0);
            world.inputs.insert(
                input,
                (
                    commonfabric_core_exec::RowKey {
                        relation,
                        id: key.id,
                    },
                    *rel.fields.keys().next()?,
                ),
            );
        }
    }
    for (key, field) in world.inputs.values() {
        if plan
            .relations
            .get(&key.relation)?
            .fields
            .get(field)?
            .storage
            == StorageClass::CollaborativeText
        {
            world.text.entry((key.clone(), *field)).or_default();
        }
    }
    Some(())
}

impl Live {
    /// Find the first declaring instance before checking the requested kind or
    /// permission. A missing or ambiguous binding ends this member lookup, and
    /// so does an input that `person`, the reader of this peer, may not read.
    pub(super) fn member_owner(
        &self,
        peer: &Peer,
        person: &crate::resolve::PathReader,
        id: [u8; 32],
        name: &ExportName,
    ) -> Result<Passed<([u8; 32], InstancePlan)>> {
        self.member_owner_with(peer, person, id, name, None, None)
    }

    /// The first instance can be a creation in this event. Its captured
    /// endpoints already name retained instances. On a branch, follow each
    /// wrapper through the inputs it had at the fork.
    pub(super) fn member_owner_with(
        &self,
        peer: &Peer,
        person: &crate::resolve::PathReader,
        mut id: [u8; 32],
        name: &ExportName,
        mut creation: Option<(InstancePlan, &super::compose::Child, &[FactoredLabel])>,
        branch: Option<u64>,
    ) -> Result<Passed<([u8; 32], InstancePlan)>> {
        let failure = |error: Box<dyn std::error::Error + Send + Sync>| {
            match error.downcast::<commonfabric_core_store::binding::Error>() {
                Ok(e) => AdminError::Store(*e),
                Err(_) => ReasonClass::Unavailable.into(),
            }
        };
        let token = String::from_utf16(&name.current.to_utf16()).map_err(|_| invalid())?;
        let mut path = crate::resolve::ExportPath::new(person);
        let mut hidden = None;
        let owner = loop {
            let (owner, initial) = if let Some((plan, child, staged)) = creation.take() {
                path.enter(plan.existence.clone());
                (plan, Some((&child.bindings, staged)))
            } else if let Some(plan) = self.instance_plan(peer, id, branch) {
                (plan, None)
            } else {
                break None;
            };
            if owner.plan.interface.delegate.is_none() {
                break Some((id, owner));
            }
            // A later release can reserve a name that was free at the fork.
            let locks = match branch {
                Some(_) if owner.lock.is_none() => Vec::new(),
                Some(_) => owner
                    .part_lock(self.core.store())
                    .map_err(failure)?
                    .into_iter()
                    .collect(),
                None => crate::resolve::lock::retained(
                    self.core.store(),
                    owner.hash,
                    owner.plan.header.lineage,
                )
                .map_err(failure)?,
            };
            if crate::resolve::lock::owns_member(&owner.plan, &locks, &token).map_err(failure)? {
                break Some((id, owner));
            }
            let next = if let Some((bindings, staged)) = initial {
                path.created(
                    self.core.store(),
                    id,
                    owner.hash,
                    &owner.plan,
                    bindings,
                    staged,
                )
            } else if let Some((view, _)) = &owner.branch {
                let bindings = self.core.bindings_at(
                    peer.session.principal,
                    Id::from_bytes(id),
                    view.base_batch,
                )?;
                let inputs = crate::resolve::BranchInputs {
                    bindings,
                    lock: locks.first(),
                };
                path.next_at(self.core.store(), id, owner.hash, &owner.plan, Some(inputs))
            } else {
                path.next(self.core.store(), id, owner.hash, &owner.plan)
            };
            let Some(next) = next.map_err(failure)? else {
                hidden = path.hidden().then_some((id, owner));
                break None;
            };
            id = next;
        };
        Ok(Passed {
            hidden,
            ..path.ends(owner)
        })
    }
}

/// Finds an instance that the peer may read.
fn readable_target(live: &Live, peer: &Peer, instance: [u8; 32]) -> Result<InstancePlan> {
    let target = live
        .instance_plan(peer, instance, None)
        .ok_or(ReasonClass::NotFound)?;
    if !peer.direct_read(live).is_some_and(|r| r.can_read()) {
        return Err(peer.missing_role(live, Role::Reader).into());
    }
    if let Some(class) = live
        .core
        .store()
        .read(|s| s.instance_label(Id::from_bytes(instance)))?
        && class != 0
    {
        let classes = commonfabric_core_store::labels::LabelStore::open(live.core.store())?;
        let source =
            classes
                .class_shape(class)
                .ok_or(commonfabric_core_store::binding::Error::Format(
                    "Missing instance label",
                ))?;
        let mut labels = commonfabric_core_kernel::LabelDictionary::new();
        let bound = labels
            .intern(source.clone())
            .map_err(commonfabric_core_store::labels::Error::from)?;
        let public = labels.public();
        if let commonfabric_core_kernel::Access::Refused(denied) = labels
            .check_write(&bound, &public)
            .map_err(commonfabric_core_store::labels::Error::from)?
        {
            return Err(AdminError::Denied(crate::protocol::Reason::label(
                denied, None,
            )));
        }
    }
    Ok(target)
}

/// Checks an instance that is bound to an input against the interface of the
/// input.
pub(super) fn validate_handle(
    live: &Live,
    peer: &Peer,
    hash: PlanHash,
    plan: &ExecutablePlan,
    interface: InterfaceId,
    instance: [u8; 32],
) -> Result<PlanHash> {
    validate_target(live, live, peer, hash, plan, interface, instance)
}

fn validate_target(
    consumer: &Live,
    live: &Live,
    peer: &Peer,
    hash: PlanHash,
    plan: &ExecutablePlan,
    interface: InterfaceId,
    instance: [u8; 32],
) -> Result<PlanHash> {
    let target = readable_target(live, peer, instance)?;
    let expected = plan
        .interface
        .requires
        .get(&interface)
        .ok_or_else(invalid)?;
    let assets = consumer
        .application
        .assets(consumer.core.store(), hash)
        .map_err(|_| invalid())?;
    let reader = assets.root(hash).ok_or_else(invalid)?.installed.verified();
    if target.plan.interface.delegate.is_some() {
        let person = live.path_reader(peer, None);
        let member = || MinimumInterface {
            inputs: Default::default(),
            outputs: Default::default(),
            queries: Default::default(),
            verbs: Default::default(),
            allow_skip: false,
        };
        // Whoever may not read the input of a wrapper can still name the wrapper: a
        // reference shows its values to nobody. Then the minimum that the wrapper
        // declares for the input has to have the member. This answer is the same
        // wherever the input leads. Each read checks the declaring plan again.
        let declaring =
            |name: &ExportName, member: MinimumInterface| -> Result<Option<InstancePlan>> {
                let passed = live.member_owner(peer, &person, instance, name)?;
                if let Some((_, owner)) = passed.owner {
                    return Ok(Some(owner));
                }
                let (_, wrapper) = passed.hidden.ok_or_else(invalid)?;
                let program = super::compose::Program::load(live, &wrapper).ok_or_else(invalid)?;
                let declared = reader.accepts_inherited(&member, &program.declaration().plan);
                declared.then_some(None).ok_or_else(invalid)
            };
        // A minimum can span several plans. Verify each field against the
        // declaration that will produce the value for this reader.
        for (&id, field) in &expected.outputs {
            if field.ty.optional
                || matches!(
                    reader.types[field.ty.ty.0 as usize],
                    TypeDef::Optional { .. }
                )
            {
                continue;
            }
            let mut alone = member();
            alone.outputs.insert(id, field.clone());
            let Some(owner) = declaring(&field.name, alone)? else {
                continue;
            };
            let program = super::compose::Program::load(live, &owner).ok_or_else(invalid)?;
            let provider = program.declaration().plan;
            if let Some(shape) = reader.field_result(field, &provider) {
                crate::exec_core::diagnostics::query_cost(&provider, shape.view);
                continue;
            }
            if !reader.copies_field(field, &provider) {
                return Err(invalid());
            }
        }
        for (&id, query) in &expected.queries {
            if matches!(reader.types[query.row_type.0 as usize], TypeDef::Row { .. }) {
                continue;
            }
            let mut alone = member();
            alone.queries.insert(id, query.clone());
            let Some(owner) = declaring(&query.name, alone)? else {
                continue;
            };
            let program = super::compose::Program::load(live, &owner).ok_or_else(invalid)?;
            let provider = program.declaration().plan;
            let binding = reader.member_query(query, &provider).ok_or_else(invalid)?;
            crate::exec_core::diagnostics::query_cost(&provider, binding.result.view);
        }
        for (&id, verb) in &expected.verbs {
            let mut alone = member();
            alone.verbs.insert(id, verb.clone());
            let Some(owner) = declaring(&verb.name, alone)? else {
                continue;
            };
            if !owner
                .plan
                .interface
                .verbs
                .values()
                .any(|v| v.name.accepts(&verb.name))
            {
                return Err(invalid());
            }
        }
        return Ok(target.hash);
    }
    let providers = live
        .application
        .assets(live.core.store(), target.hash)
        .map_err(|_| invalid())?;
    let provider = providers
        .root(target.hash)
        .ok_or_else(invalid)?
        .installed
        .verified();
    if !reader.accepts_minimum(expected, &provider) {
        return Err(invalid());
    }
    for field in expected.outputs.values() {
        if let Some(shape) = reader.field_result(field, &provider) {
            crate::exec_core::diagnostics::query_cost(&provider, shape.view);
        }
    }
    for query in expected.queries.values() {
        if let Some(binding) = reader.member_query(query, &provider) {
            crate::exec_core::diagnostics::query_cost(&provider, binding.result.view);
        }
    }
    Ok(target.hash)
}

/// Labels each reference to an instance that only some people may know of with the
/// label of the instance's existence. The sender's argument does not say it, and a
/// handler could store the reference where others can read it.
pub(super) fn observe_instances(
    value: &mut commonfabric_core_exec::Datum,
    protected: &BTreeMap<Id, commonfabric_core_kernel::TimedLabel>,
    labels: &mut commonfabric_core_kernel::LabelDictionary,
) -> Option<()> {
    use commonfabric_core_exec::{Reference, Value};
    each_reference(value, &mut |value| {
        if let Value::Reference(Reference::Handle(id)) = &*value.value
            && let Some(existence) = protected.get(id)
        {
            let by = labels.observed(existence).ok()?;
            value.label = labels
                .passed_on(&[&value.label], commonfabric_core_kernel::LedBy::Data(&by))
                .ok()?;
        }
        Some(())
    })
}

/// Replaces each qualified address of an instance in a value of the tab with the
/// handle that this space stores for it, and notes the address.
pub(super) fn store_handles(
    value: &mut commonfabric_core_exec::Datum,
    external: &mut BTreeMap<Id, commonfabric_core_store::instances::ExternalInstance>,
) -> Option<()> {
    use commonfabric_core_exec::{Reference, Value};
    each_reference(value, &mut |value| {
        if let Value::Reference(Reference::ExternalInstance(target)) = &*value.value {
            let target = commonfabric_core_store::instances::ExternalInstance {
                space: target.0,
                instance: target.1,
            };
            let handle = target.handle();
            external.insert(handle, target);
            value.value = std::rc::Rc::new(Value::Reference(Reference::Handle(handle)));
        }
        Some(())
    })
}

/// Visits each reference in a value, at any depth, until one has no answer.
pub(super) fn each_reference(
    value: &mut commonfabric_core_exec::Datum,
    visit: &mut dyn FnMut(&mut commonfabric_core_exec::Datum) -> Option<()>,
) -> Option<()> {
    use commonfabric_core_exec::Value as V;
    if matches!(&*value.value, V::Reference(_)) {
        return visit(value);
    }
    let mut child = |item: &mut commonfabric_core_exec::Datum| each_reference(item, visit);
    match std::rc::Rc::make_mut(&mut value.value) {
        V::Record(items) => items.values_mut().try_for_each(child),
        V::Array(items) | V::Set(items) => items.iter_mut().try_for_each(child),
        V::Map(entries) => entries.iter_mut().try_for_each(|(k, v)| {
            child(k)?;
            child(v)
        }),
        V::Some(item) | V::Union { payload: item, .. } => child(item),
        _ => Some(()),
    }
}

/// Replaces qualified wire addresses with their storage handles. Only
/// declared instance slots can introduce a handle into a verb. A value of the
/// tab (`kept`) can also hold a handle of another kind, which stays as it is.
pub(super) fn instance_arguments(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: &mut commonfabric_core_exec::Datum,
    edges: &mut BTreeSet<(Id, InterfaceId)>,
    external: &mut BTreeMap<Id, commonfabric_core_store::instances::ExternalInstance>,
    kept: bool,
) -> Option<()> {
    use commonfabric_core_exec::{Reference, Value as V};
    let field = &plan.types[ty.0 as usize];
    let mut child = |ty, item: &mut commonfabric_core_exec::Datum| {
        instance_arguments(plan, ty, item, edges, external, kept)
    };
    match std::rc::Rc::make_mut(&mut value.value) {
        V::Reference(r @ (Reference::Handle(_) | Reference::ExternalInstance(_))) => {
            let TypeDef::Reference {
                kind: RefKind::Instance { interface },
            } = field
            else {
                return (kept && matches!(r, Reference::Handle(_))).then_some(());
            };
            let id = match r {
                Reference::Handle(id) => *id,
                Reference::ExternalInstance(target) => {
                    let target = commonfabric_core_store::instances::ExternalInstance {
                        space: target.0,
                        instance: target.1,
                    };
                    let id = target.handle();
                    external.insert(id, target);
                    *r = Reference::Handle(id);
                    id
                }
                _ => unreachable!(),
            };
            edges.insert((id, *interface));
        }
        V::Record(items) => {
            for (&id, item) in items {
                let ty = match field {
                    TypeDef::Row { fields } => fields.get(&FieldId(id))?.ty,
                    TypeDef::Record { fields } => fields.get(&id)?.ty,
                    _ => return None,
                };
                child(ty, item)?;
            }
        }
        V::Array(items) | V::Set(items) => {
            let (TypeDef::Array { element } | TypeDef::Set { element }) = field else {
                return None;
            };
            for item in items {
                child(*element, item)?;
            }
        }
        V::Map(entries) => {
            let TypeDef::Map { key, value } = field else {
                return None;
            };
            for (k, v) in entries {
                child(*key, k)?;
                child(*value, v)?;
            }
        }
        V::Some(item) => {
            let (TypeDef::Optional { value } | TypeDef::Available { value }) = field else {
                return None;
            };
            child(*value, item)?;
        }
        V::Union { tag, payload } => {
            let TypeDef::Union { cases } = field else {
                return None;
            };
            child(*cases.get(tag)?, payload)?;
        }
        _ => {}
    }
    Some(())
}

/// Find both possible materializations without touching unrelated fields.
pub(in crate::directory) fn rebind(
    live: &Live,
    peer: &Peer,
    instance: [u8; 32],
    input: InputId,
    binding: &Binding,
) -> Result<Vec<(RelationKey, commonfabric_core_store::binding::Row)>> {
    let mut result = vec![];
    let (value, label) = match &binding.source {
        Source::Value(value) => (value.value.clone(), value.label),
        Source::Instance(edge) => (Value::Ref(edge.instance), edge.label),
        _ => return Ok(result),
    };
    let installed = live
        .instance_plan(peer, instance, None)
        .ok_or(ReasonClass::NotFound)?;
    let plan = &installed.plan;
    let Some(bytes) = installed.lock.as_deref() else {
        return Ok(result);
    };
    let lock = PlanLock::parse(std::str::from_utf8(bytes).map_err(|_| invalid())?)
        .map_err(|_| invalid())?;
    let Some((root, name)) = lock.exports.active.iter().find_map(|(k, &id)| {
        if id == input.0 {
            k.strip_prefix("input:")?.rsplit_once('.')
        } else {
            None
        }
    }) else {
        return Ok(result);
    };
    let Some(&relation) = lock.relations.active.get(&format!("{root}/PerSpace")) else {
        return Ok(result);
    };
    let Some(&field) = lock.fields.get(&relation).and_then(|f| f.active.get(name)) else {
        return Ok(result);
    };
    let relation = RelationId(relation);
    let Some(column) = plan
        .relations
        .get(&relation)
        .and_then(|r| r.fields.get(&FieldId(field)))
    else {
        return Ok(result);
    };
    let value = match &binding.source {
        Source::Value(_) => stored_value(plan, column.ty.ty, &value).ok_or_else(invalid)?,
        _ => value,
    };
    let key = RelationKey {
        lineage: plan.header.lineage,
        relation,
    };
    let owner = Id::from_bytes(instance);
    for id in [
        client::session_key(instance, relation, 0).id,
        exec_core::install::space_state(&live.application.identity, owner, key.lineage, relation),
    ] {
        // The instance can run an earlier plan than the table of the row.
        let own = &plan.relations[&relation];
        let plans = &live.application.plans;
        let (row, table) = live.core.store().read(|s| {
            let table = super::layout::installed_plan(plans, s, key, own)?;
            Ok((s.get(key, id.as_bytes())?, table))
        })?;
        let table = table.as_ref().map(|(_, plan)| &plan.relations[&relation]);
        let table = table.unwrap_or(own);
        if !table.fields.contains_key(&FieldId(field)) {
            continue;
        }
        if let Some(mut row) = row {
            if row.owner != instance || row.partition != 0 {
                return Err(invalid());
            }
            row.fields.insert(field, value.clone());
            row.field_labels.insert(field, label);
            let labels = LabelStore::open(live.core.store()).map_err(|_| invalid())?;
            exec_core::index_classes(&mut row, table, &labels, |shape| labels.find_class(shape))
                .map_err(|_| invalid())?;
            result.push((key, row));
        }
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_ir::plan::{Confidentiality, IntegrityExpr, PolicyAtom, PolicyClause};

    /// A removal edits only its own relation. An unknown write needs a
    /// batch boundary without making a fixed audience editable.
    #[test]
    fn an_edit_can_remove_the_row_that_names_the_people() {
        let source = r#"
import {handler, pattern, UI, type PatternState} from "@commonfabric/pattern-language";
type State = { rows: { name: string }[] };
const drop = handler<void, State>((_, s) => {
    const row = s.rows.at(0);
    if (row !== undefined) s.rows.remove(row);
});
export const Page = pattern((s: PatternState<State>) => ({drop: drop(s), [UI]: <p/>}));
"#;
        let (_, compiled) = crate::directory::remote::tests::compile(source);
        let plan = commonfabric_core_ir::plan::decode_executable(&compiled.plan_bytes).unwrap();
        let mut handler = plan
            .handlers
            .values()
            .find(|h| !h.effects.removes.is_empty())
            .unwrap()
            .clone();
        let relation = *handler.effects.removes.iter().next().unwrap();
        let field = *plan.relations[&relation].fields.keys().next().unwrap();
        let chosen = |place: FieldUse| place == FieldUse { relation, field };
        assert!(may_write(&plan, &handler, chosen, false));
        assert!(!may_write(
            &plan,
            &handler,
            |place| place.relation != relation,
            false
        ));
        handler.effects = Default::default();
        handler
            .effects
            .writes_through_parameters
            .insert(ParameterId(u32::MAX), [field].into());
        assert!(!may_write(&plan, &handler, chosen, false));
        assert!(may_write(&plan, &handler, chosen, true));
    }

    // A role that is a field of another row ends with that row, for each policy that
    // uses it and for no other.
    #[test]
    fn a_role_from_another_row_ends_with_that_row() {
        let (role, other) = (InputId(1), InputId(2));
        let uses = |input| PolicyDef {
            confidentiality: Confidentiality {
                clauses: [PolicyClause {
                    alternatives: [PolicyAtom {
                        kind: 0,
                        parameters: vec![AtomParameter::Input { input }],
                        guards: Default::default(),
                        evidence: Default::default(),
                    }]
                    .into(),
                }]
                .into(),
            },
            integrity: IntegrityExpr::None,
            authorship: None,
            represented_principal: None,
            authorized_writers: None,
        };
        let ends = Reference {
            value: Value::Array(vec![]),
            stored: Default::default(),
            rules: vec![],
            roles: BTreeMap::new(),
            role_lenders: BTreeSet::new(),
            role_rows: vec![],
            required: None,
            evidence: Default::default(),
            position: Default::default(),
            expiry: Some(100),
        };
        let references = References::from([(role, ends)]);
        let expiry = reference_expiry(&references, 100);
        assert!(!expiry.passed(100));
        assert!(expiry.passed(101));
        assert_eq!(reference_expiry(&references, 101).0, None);
        for (input, time, expected) in [(role, 100, true), (role, 101, false), (other, 101, true)] {
            assert_eq!(current(&[&uses(input)], &references, time), expected);
        }
    }

    /// A stored list counts before the one of the binding. A role has only people
    /// whom every instance that lends a collection has too, and nobody if it is not
    /// known where the list is stored.
    #[test]
    fn a_role_has_the_people_of_the_stored_lists() {
        use commonfabric_core_store::instances::Labeled;
        let role = InputId(1);
        let person = |n: u8| did(&[n; 32]);
        let list = |people: &[u8]| {
            let people = people
                .iter()
                .map(|&n| Some(Value::Text(person(n).into_bytes())));
            Value::Array(people.collect())
        };
        let bound = |people: &[u8]| {
            let (label, value) = (0, list(people));
            let binding = Binding {
                source: Source::Value(Labeled { label, value }),
                fields: BTreeMap::new(),
                allow_skip: false,
            };
            BTreeMap::from([(role, binding)])
        };
        let stored = |people: &[u8]| {
            let found = Some((list(people), BTreeSet::from([0])));
            People::from([(role, found)])
        };
        let private = Some((list(&[1]), BTreeSet::from([0, 7])));
        let malformed = Some((Value::Text(vec![]), BTreeSet::from([0])));
        let (private, unknown) = ([(role, private)].into(), [(role, None)].into());
        let none = People::new();
        let lender =
            |bindings, values| BTreeMap::from([(Id::from_bytes([0; 32]), (bindings, values))]);
        let cases = [
            (none.clone(), BTreeMap::new(), Some(vec![1, 2])),
            (stored(&[3, 2]), BTreeMap::new(), Some(vec![3, 2])),
            (stored(&[]), BTreeMap::new(), Some(vec![])),
            (private, BTreeMap::new(), None),
            (unknown, BTreeMap::new(), None),
            (People::from([(role, malformed)]), BTreeMap::new(), None),
            (
                none.clone(),
                lender(bound(&[2, 3]), none.clone()),
                Some(vec![2]),
            ),
            (
                none.clone(),
                lender(bound(&[1]), stored(&[4, 2])),
                Some(vec![2]),
            ),
            (none.clone(), lender(BTreeMap::new(), none.clone()), None),
        ];
        for (n, (values, lenders, expected)) in cases.into_iter().enumerate() {
            let present = Present { values, lenders };
            let parameters = [AtomParameter::Input { input: role }];
            let none = References::new();
            let found = current_roles(parameters.iter(), &bound(&[1, 2]), &present, &none, None);
            let expected = expected.map(|people| people.into_iter().map(person).collect());
            assert_eq!(found, Roles::from([(role, expected)]), "case {n}");
        }
    }

    #[test]
    fn an_unavailable_role_does_not_close_another_role() {
        let (private, public) = (InputId(1), InputId(2));
        let member = did(&[2; 32]);
        let list = Value::Array(vec![Some(Value::Text(member.clone().into_bytes()))]);
        let present = Present {
            values: People::from([
                (private, Some((list.clone(), BTreeSet::from([7])))),
                (public, Some((list, BTreeSet::from([0])))),
            ]),
            lenders: BTreeMap::new(),
        };
        let parameters = [private, public].map(|input| AtomParameter::Input { input });
        let roles = current_roles(
            parameters.iter(),
            &BTreeMap::new(),
            &present,
            &References::new(),
            None,
        );
        assert_eq!(roles[&private], None);
        assert_eq!(roles[&public], Some(vec![member.clone()]));
        let readers = people(roles);
        assert!(readers[&private].is_empty());
        assert_eq!(readers[&public], [member]);
    }
}
