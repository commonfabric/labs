//! Values that the server looked up for the views which a page computes and for
//! the handlers that it predicts (REPLICA-60): what a wish found, and fields of
//! other instances. The page cannot look them up again, so it gets each with the
//! labels of everything that decided it.

use std::sync::Arc;

use commonfabric_core_kernel::Label;
#[cfg(not(target_arch = "wasm32"))]
use commonfabric_core_store::schema::Value as Stored;

use crate::handles::visit_handles;

#[cfg(not(target_arch = "wasm32"))]
use super::views::portable;
use super::{views::Field, *};

/// What the server looks up.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Lookup {
    /// The value of an input that has a wish.
    Wish(InputId),
    /// A field of another instance.
    Member(Id, InterfaceId, ExportFieldId),
}

/// The value of a lookup that succeeded.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Found {
    pub value: Field,

    /// The label of the fact that the person may read this field of the instance.
    /// A view that asks whether the field is available depends on it.
    pub readable: Option<Label>,
}

/// The looked-up values of a page. In a change, `None` says that the page no
/// longer has the value.
pub type LookedUp = PlanTable<Lookup, Option<Arc<Found>>>;

/// The instances that some value names, each with the interface of its place.
pub type Instances = Vec<(Id, InterfaceId)>;

/// The values that the server has looked up and that the page may get, each with
/// the instances that it names.
#[cfg(not(target_arch = "wasm32"))]
#[derive(Default)]
pub struct Known(BTreeMap<Lookup, (Arc<Found>, Instances)>);

#[cfg(not(target_arch = "wasm32"))]
impl Known {
    /// Takes the values of `wishes`, and what the world has of `members`, the
    /// fields of other instances. `supplied` has the wishes whose value does not
    /// come from the designated root. `clearances` are those of the person and of
    /// the display. Left out is a lookup that failed or still waits, and a value
    /// that one of the two may not read.
    pub fn new(
        evaluator: &Evaluator,
        labels: &mut LabelDictionary,
        clearances: [&Clearance; 2],
        supplied: &BTreeMap<InputId, Datum>,
        wishes: impl Iterator<Item = InputId>,
        members: &PlanKeys<(InterfaceId, ExportFieldId)>,
    ) -> Self {
        let (plan, world) = (evaluator.plan(), evaluator.world);
        let mut known = BTreeMap::new();
        let mut add = |lookup, value: &Datum, readable, labels: &mut LabelDictionary| {
            let mut parts = std::iter::once(value).chain(readable);
            let shown = parts.all(|part| {
                let mut may = clearances.iter();
                may.all(|one| crate::cfc::readable(part, one, labels).unwrap_or(false))
            });
            if shown && let Some(found) = Found::new(plan, lookup, value, readable, labels) {
                let instances = found.instances(plan, lookup);
                known.insert(lookup, (Arc::new(found), instances));
            }
        };
        for input in wishes {
            // A view can tell an offer that the person may not read from no offer,
            // which a handler cannot.
            if evaluator.goes_without(input).is_some() {
                continue;
            }
            let value = match supplied.get(&input) {
                Some(value) => value.clone(),
                None => match evaluator.as_view().looked_up(input, false, labels) {
                    Ok(value) => value,
                    Err(_) => continue,
                },
            };
            add(Lookup::Wish(input), &value, None, labels);
        }
        for (slot, value) in &world.member_values {
            if let &(id, interface, Some(field)) = slot
                && members.contains(&(interface, field))
                && world.withheld.source(slot).is_none()
            {
                let readable = world.member_unavailable.get(slot);
                add(
                    Lookup::Member(id, interface, field),
                    value,
                    readable,
                    labels,
                );
            }
        }
        Self(known)
    }

    pub fn get(&self, lookup: Lookup) -> Option<&(Arc<Found>, Instances)> {
        self.0.get(&lookup)
    }
}

/// The instances that stored rows of `relation` name.
#[cfg(not(target_arch = "wasm32"))]
pub fn instances<'a>(
    plan: &ExecutablePlan,
    relation: RelationId,
    rows: impl IntoIterator<Item = &'a ConfirmedRow>,
) -> Instances {
    let fields = &plan.relations[&relation].fields;
    let mut found = vec![];
    for entry in rows {
        for (&id, value) in &entry.row.fields {
            if let Some(field) = fields.get(&FieldId(id)) {
                visit_stored(plan, field.ty.ty, value, &mut |one| found.push(one));
            }
        }
    }
    found
}

/// Visits the instances that a stored value names.
#[cfg(not(target_arch = "wasm32"))]
fn visit_stored(
    plan: &ExecutablePlan,
    ty: TypeId,
    value: &Stored,
    visit: &mut impl FnMut((Id, InterfaceId)),
) {
    match (&plan.types[ty.0 as usize], value) {
        (TypeDef::Optional { value: ty }, _) => visit_stored(plan, *ty, value, visit),
        (
            TypeDef::Reference {
                kind: RefKind::Instance { interface },
            },
            Stored::Ref(id),
        ) => visit((Id::from_bytes(*id), *interface)),
        (TypeDef::Record { fields }, Stored::Record(values)) => {
            for (id, value) in values {
                if let Some(field) = fields.get(id) {
                    visit_stored(plan, field.ty, value, visit);
                }
            }
        }
        (TypeDef::Array { element }, Stored::Array(items)) => {
            for item in items.iter().flatten() {
                visit_stored(plan, *element, item, visit);
            }
        }
        (TypeDef::Union { cases }, Stored::Union(tag, Some(value))) => {
            if let Some(ty) = cases.get(tag) {
                visit_stored(plan, *ty, value, visit);
            }
        }
        _ => {}
    }
}

impl Lookup {
    /// The type of the value. There is none for a lookup that `plan` lacks.
    fn ty(&self, plan: &ExecutablePlan) -> Option<FieldType> {
        match self {
            Self::Wish(input) => {
                let input = plan.inputs.get(input).filter(|def| def.wish.is_some())?;
                Some(FieldType {
                    ty: input.ty,
                    // A query can read an absent value of any type.
                    optional: true,
                    requires_integrity: input.requires_integrity,
                })
            }
            Self::Member(_, interface, field) => {
                let interface = plan.interface.requires.get(interface)?;
                Some(interface.outputs.get(field)?.ty.clone())
            }
        }
    }
}

impl Found {
    /// The value as it is sent. Nothing is sent of a lookup without a result, or
    /// of a value that refers to rows, which the page may lack.
    #[cfg(not(target_arch = "wasm32"))]
    fn new(
        plan: &ExecutablePlan,
        lookup: Lookup,
        value: &Datum,
        readable: Option<&Datum>,
        labels: &LabelDictionary,
    ) -> Option<Self> {
        let readable = match readable {
            Some(status) if *status.value == Value::Bool(false) => {
                Some(portable(labels, &status.label).ok()?)
            }
            Some(_) => return None,
            None => None,
        };
        let value = Field::pack(plan, &lookup.ty(plan)?, value, labels).ok()?;
        let complete = value.reason.is_none() && value.references.is_empty();
        complete.then_some(Self { value, readable })
    }

    /// The size of the value, and the number of items in its lists.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn size(&self) -> (usize, usize) {
        fn items(value: &Stored) -> usize {
            match value {
                Stored::Array(list) => list.len() + list.iter().flatten().map(items).sum::<usize>(),
                Stored::Record(fields) => fields.values().map(items).sum(),
                Stored::Union(_, Some(value)) => items(value),
                _ => 0,
            }
        }
        let value = self.value.value.as_ref();
        value.map_or((0, 0), |value| (value.decoded_bytes(), items(value)))
    }

    /// The instances that the value names.
    #[cfg(not(target_arch = "wasm32"))]
    fn instances(&self, plan: &ExecutablePlan, lookup: Lookup) -> Instances {
        let mut found = vec![];
        if let (Some(ty), Some(value)) = (lookup.ty(plan), &self.value.value) {
            visit_stored(plan, ty.ty, value, &mut |one| found.push(one));
        }
        found
    }

    /// Every label of the value.
    pub fn labels(&self) -> impl Iterator<Item = &Label> {
        self.value.labels.iter().chain(&self.readable)
    }

    /// The value and, for a field of an instance, that the person may read it.
    fn restore(
        &self,
        plan: &ExecutablePlan,
        lookup: Lookup,
        labels: &mut LabelDictionary,
    ) -> Result<(Datum, Option<Datum>), Refusal> {
        let ty = lookup.ty(plan).ok_or(Refusal::InvalidInput)?;
        if self.value.reason.is_some() || !self.value.references.is_empty() {
            return Err(Refusal::InvalidInput);
        }
        let value = self.value.restore(plan, &ty, labels)?;
        let readable = match &self.readable {
            Some(label) => {
                let label = labels.intern(label.clone()).map_err(|_| Refusal::Refused)?;
                Some(Datum::new(Value::Bool(false), label))
            }
            None => None,
        };
        Ok((value, readable))
    }
}

/// Whether a change puts an instance where the views in `computed` read its
/// fields, and the page lacks one of them.
pub(super) fn lacks_field<'a>(
    changes: impl Iterator<Item = &'a RowChange>,
    plan: &ExecutablePlan,
    computed: &PlanKeys<ViewId>,
    world: &World,
) -> bool {
    let mut instances = vec![];
    let mut visit = |relation: RelationId, field: FieldId, value: &Datum| {
        let ty = plan.relations.get(&relation)?.fields.get(&field)?.ty.ty;
        visit_handles(plan, ty, value, &mut |id, interface| {
            instances.push((id, interface))
        })
        .ok()
    };
    for change in changes {
        match change {
            RowChange::Set(key, field, value) => {
                visit(key.relation, *field, value);
            }
            RowChange::Create(key, row) => {
                for (field, value) in &row.fields {
                    visit(key.relation, *field, value);
                }
            }
            _ => {}
        }
    }
    if instances.is_empty() {
        return false;
    }
    let fields = fields(plan, computed);
    let mut seen = PlanKeys::new();
    while let Some((id, interface)) = instances.pop() {
        for &(_, field) in fields.iter().filter(|field| field.0 == interface) {
            let slot = (id, interface, Some(field));
            let Some(value) = world.member_values.get(&slot) else {
                return true;
            };
            // The value can name other instances, whose fields the views read too.
            if seen.insert(slot)
                && let Some(ty) = Lookup::Member(id, interface, field).ty(plan)
            {
                let mut visit = |id, interface| instances.push((id, interface));
                let _ = visit_handles(plan, ty.ty, value, &mut visit);
            }
        }
    }
    false
}

/// The fields of other instances that `views` read, also through other views.
fn fields(
    plan: &ExecutablePlan,
    views: &PlanKeys<ViewId>,
) -> PlanKeys<(InterfaceId, ExportFieldId)> {
    let mut functions = vec![];
    let mut pending: Vec<_> = views.iter().copied().collect();
    let mut seen = PlanKeys::new();
    while let Some(id) = pending.pop() {
        let Some(view) = plan.views.get(&id).filter(|_| seen.insert(id)) else {
            continue;
        };
        let query = &plan.queries[&view.query];
        functions.extend(query.dependencies(plan).functions);
        let inputs = view.inputs.iter().chain(&query.inputs);
        pending.extend(inputs.filter_map(|input| match input {
            ViewInput::View { view } => Some(*view),
            _ => None,
        }));
    }
    commonfabric_core_verify::member_fields(plan, functions)
}

/// What changes `old` into `new`.
pub(super) fn changes(old: &LookedUp, new: &LookedUp) -> LookedUp {
    let gone = old.keys().filter(|lookup| !new.contains_key(lookup));
    let gone = gone.map(|lookup| (*lookup, None));
    let changed = new.iter().filter(|(id, found)| old.get(id) != Some(found));
    gone.chain(changed.map(|(id, found)| (*id, found.clone())))
        .collect()
}

/// Gives `changed`, which has what [`changes`] gave, the other values of `old`.
pub(super) fn complete(changed: &mut LookedUp, old: &LookedUp) {
    for (lookup, found) in old {
        if !changed.contains_key(lookup) {
            changed.insert(*lookup, found.clone());
        }
    }
    changed.retain(|_, found| found.is_some());
}

/// Lets the views of a page read the values.
pub(super) fn bind(
    looked_up: &LookedUp,
    plan: &ExecutablePlan,
    world: &mut World,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    for (&lookup, found) in looked_up {
        let found = found.as_ref().ok_or(Refusal::InvalidInput)?;
        let (value, readable) = found.restore(plan, lookup, labels)?;
        match lookup {
            Lookup::Wish(input) => {
                world.looked_up.insert(input, value);
            }
            Lookup::Member(id, interface, field) => {
                let slot = (id, interface, Some(field));
                world.member_values.insert(slot, value);
                if let Some(readable) = readable {
                    world.member_unavailable.insert(slot, readable);
                }
            }
        }
    }
    Ok(())
}

/// Checks that each of `clearances` may read all of the values.
pub(super) fn check(
    looked_up: &LookedUp,
    plan: &ExecutablePlan,
    clearances: [&Clearance; 2],
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    for (&lookup, found) in looked_up {
        let found = found.as_ref().ok_or(Refusal::InvalidInput)?;
        let (value, readable) = found.restore(plan, lookup, labels)?;
        for clearance in clearances {
            for part in std::iter::once(&value).chain(&readable) {
                if !crate::cfc::readable(part, clearance, labels).map_err(|_| Refusal::Refused)? {
                    return Err(crate::cfc::Cause::Clearance.refused());
                }
            }
        }
    }
    Ok(())
}
