//! A provider query runs at the reader's pinned source position. Arguments
//! and results cross a dictionary boundary independently.

use super::*;
use crate::{across::transfer_observing, runtime::join_labels};
use commonfabric_core_verify::{MemberResult, Translation};
use std::{
    cell::RefCell,
    collections::{BTreeMap, BTreeSet},
    rc::Rc,
};

/// Methods and plain fields use independent ordinal spaces.
#[derive(Clone, Copy, Ord, PartialOrd, Eq, PartialEq)]
pub enum Member {
    Method(ExportQueryId),
    Window(ExportFieldId),
}

struct Window<'a> {
    count: usize,
    filter: Option<(u32, &'a Text)>,
}

impl<'a> Window<'a> {
    fn new(args: &'a [Datum]) -> Result<Self, Refusal> {
        let (bound, rest) = args.split_first().ok_or(Refusal::InvalidInput)?;
        let Value::Int(n) = *bound.value else {
            return Err(Refusal::InvalidInput);
        };
        let count = usize::try_from(n).map_err(|_| Refusal::InvalidInput)?;
        if count > commonfabric_core_oplib::collections::MAX_ELEMENTS {
            return Err(Refusal::Limit);
        }
        let filter = match rest {
            [] => None,
            [column, key] => {
                let (Value::Int(column), Value::Text(key)) = (&*column.value, &*key.value) else {
                    return Err(Refusal::InvalidInput);
                };
                Some((
                    u32::try_from(*column).map_err(|_| Refusal::InvalidInput)?,
                    key,
                ))
            }
            _ => return Err(Refusal::InvalidInput),
        };
        Ok(Self { count, filter })
    }

    // Every predicate observes membership, including misses after the
    // prefix has filled. Keep only the requested matches for transfer. A
    // predicate over a failed value gives its reason.
    fn include(
        &self,
        item: &Datum,
        shape: &Translation,
        membership: &mut TimedLabel,
        labels: &mut LabelDictionary,
        remaining: &mut u64,
    ) -> Result<Result<bool, UnavailableReason>, Refusal> {
        let Some((column, needle)) = self.filter else {
            return Ok(Ok(true));
        };
        let Value::Record(fields) = &*item.value else {
            return Err(Refusal::InvalidInput);
        };
        let column = match shape {
            Translation::Copy => column,
            Translation::Record(mapping) => {
                *remaining = remaining
                    .checked_sub(mapping.len() as u64)
                    .ok_or(Refusal::Limit)?;
                mapping
                    .iter()
                    .find(|c| c.target == column)
                    .ok_or(Refusal::InvalidInput)?
                    .source
            }
            _ => return Err(Refusal::InvalidInput),
        };
        let field = fields.get(&column).ok_or(Refusal::InvalidInput)?;
        *membership = join(labels, membership, &item.label)?;
        *membership = join(labels, membership, &field.label)?;
        let value = match &*field.value {
            Value::Text(value) => value,
            Value::Reason(reason) => return Ok(Err(*reason)),
            _ => return Err(Refusal::InvalidInput),
        };
        *remaining = remaining
            .checked_sub(1 + (value.index_key().len() + needle.index_key().len()) as u64)
            .ok_or(Refusal::Limit)?;
        Ok(Ok(value == needle))
    }
}

/// A read of what another instance has that gives no value.
#[derive(Debug)]
pub(crate) struct FailedRead {
    pub refusal: Refusal,
    /// The label of what was read before, if anything was. The failure depends
    /// on it. It is an error if the label cannot be computed.
    pub label: Result<Option<TimedLabel>, Refusal>,
}

/// A refusal before anything is read.
impl From<Refusal> for FailedRead {
    fn from(refusal: Refusal) -> Self {
        let label = Ok(None);
        Self { refusal, label }
    }
}

impl FailedRead {
    fn after(refusal: Refusal, read: Result<TimedLabel, Refusal>) -> Self {
        let label = read.map(Some);
        Self { refusal, label }
    }

    /// Carries the label to the reader's dictionary. The failure also has the
    /// audience of its source.
    fn across(
        self,
        from: &LabelDictionary,
        to: &mut LabelDictionary,
        audience: &TimedLabel,
    ) -> Self {
        let read = self.label.and_then(|label| {
            let label = label.unwrap_or_else(|| from.public());
            let label = Datum::new(Value::Undefined, label);
            Ok(transfer_observing(&label, from, to, audience)?.label)
        });
        Self::after(self.refusal, read)
    }
}

/// Reads a window of an array the reader already holds whole. A mounted child
/// does so, because its parent projects the instance for both of them.
pub(crate) fn window(
    array: &Datum,
    args: &[Datum],
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<(Datum, usize), FailedRead> {
    let window = Window::new(args)?;
    window_of(array, &window, labels, remaining)
        .map_err(|refusal| FailedRead::after(refusal, read_label(array, labels)))
}

fn window_of(
    array: &Datum,
    window: &Window<'_>,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<(Datum, usize), Refusal> {
    let items = match &*array.value {
        Value::Array(items) => items,
        Value::Reason(_) => return Ok((array.clone(), array.value.allocation_bytes())),
        _ => return Err(Refusal::InvalidInput),
    };
    let mut membership = array.label.clone();
    let mut failed = None;
    let mut values = Vec::with_capacity(window.count.min(items.len()));
    for item in items {
        *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
        match window.include(item, &Translation::Copy, &mut membership, labels, remaining)? {
            Ok(true) if values.len() < window.count => values.push(item.clone()),
            Ok(_) => {}
            Err(reason) => failed = failed.or(Some(reason)),
        }
    }
    let value = Datum::new(list(values, failed), membership);
    let bytes = transfer_size(&value)?;
    Ok((value, bytes))
}

/// A failed element, or one that a predicate cannot decide, makes the whole
/// list unavailable (VIEW-80).
fn list(values: Vec<Datum>, failed: Option<UnavailableReason>) -> Value {
    failed.map_or(Value::Array(values), Value::Reason)
}

/// Keeps an already admitted executable and its imports alive for one read.
pub trait SourcePlan {
    fn plan(&self) -> VerifiedPlan<'_>;
    fn identity(&self) -> Option<&SpaceIdentity> {
        None
    }
}

impl SourcePlan for commonfabric_core_verify::InstalledPlan {
    fn plan(&self) -> VerifiedPlan<'_> {
        self.verified()
    }
}

/// The provider's rows, identities and policy snapshot have the lifetime
/// of this reader's projection. A new projection replaces the whole source.
pub struct QuerySource {
    plan: Rc<dyn SourcePlan>,
    world: World,
    session: Session,
    labels: Option<RefCell<LabelDictionary>>,
    audience: TimedLabel,
    indexes: RefCell<crate::runtime::ProviderIndexes>,
}

#[derive(Clone, Copy)]
pub(crate) struct Lookup<'a> {
    pub query: QueryId,
    pub world: &'a World,
    pub plan: &'a VerifiedPlan<'a>,
    pub session: &'a Session,
    pub indexes: &'a RefCell<crate::runtime::ProviderIndexes>,
}

fn join(
    labels: &mut LabelDictionary,
    a: &TimedLabel,
    b: &TimedLabel,
) -> Result<TimedLabel, Refusal> {
    labels.join_ids(a, b).map_err(|_| Refusal::Refused)
}

fn read_label(value: &Datum, labels: &mut LabelDictionary) -> Result<TimedLabel, Refusal> {
    value.joined_label(labels).map_err(|_| Refusal::Refused)
}

fn translate(
    value: &Datum,
    shape: &Translation,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<Datum, Refusal> {
    *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
    let data = match (shape, &*value.value) {
        (Translation::Copy, _)
        | (Translation::Optional(_) | Translation::OptionalColumn(_), Value::Undefined) => {
            return Ok(value.clone());
        }
        (_, Value::Reason(reason)) => Value::Reason(*reason),
        (Translation::OptionalColumn(ty), _) => {
            Value::Some(translate(value, ty, labels, remaining)?)
        }
        (Translation::Optional(ty), Value::Some(v)) => {
            Value::Some(translate(v, ty, labels, remaining)?)
        }
        (Translation::Array(ty), Value::Array(items)) => Value::Array(
            items
                .iter()
                .map(|v| translate(v, ty, labels, remaining))
                .collect::<Result<_, _>>()?,
        ),
        (Translation::Map(ty), Value::Map(entries)) => Value::Map(
            entries
                .iter()
                .map(|(k, v)| Ok((k.clone(), translate(v, ty, labels, remaining)?)))
                .collect::<Result<_, _>>()?,
        ),
        (Translation::Union(cases), Value::Union { tag, payload }) => Value::Union {
            tag: *tag,
            payload: translate(
                payload,
                cases.get(tag).ok_or(Refusal::InvalidInput)?,
                labels,
                remaining,
            )?,
        },
        (Translation::Record(columns), Value::Record(fields)) => {
            let mut result = PlanTable::new();
            for column in columns {
                match fields.get(&column.source) {
                    // A computed field can be present and `undefined`.
                    Some(v) if column.optional && *v.value == Value::Undefined => {
                        *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
                        result.insert(column.target, v.clone());
                    }
                    Some(v) => {
                        let next = match (&*v.value, &column.value) {
                            (_, Translation::Optional(_) | Translation::OptionalColumn(_)) => None,
                            // An optional column of a row has a wrapper.
                            (Value::Some(inner), _) if column.optional => Some(inner),
                            _ => None,
                        };
                        let mut value =
                            translate(next.unwrap_or(v), &column.value, labels, remaining)?;
                        if next.is_some() {
                            value.label = join(labels, &value.label, &v.label)?;
                        }
                        result.insert(column.target, value);
                    }
                    None if column.optional => {
                        *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
                    }
                    None => return Err(Refusal::Missing),
                }
            }
            Value::Record(result)
        }
        _ => return Err(Refusal::InvalidInput),
    };
    let label = labels
        .without_authorship(&value.label)
        .map_err(|_| Refusal::Refused)?;
    Ok(Datum::new(data, label))
}

/// Puts every optional record field of a provider's rows in the form an input
/// holds: the bare value, or no value. A pattern computes such a field as
/// `Some`, whose label moves to the value it holds. Each value that it visits
/// counts in `remaining`.
pub fn bare_fields(
    plan: &ExecutablePlan,
    query: QueryId,
    output: &mut QueryOutput,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<(), Refusal> {
    let row_type = plan.queries[&query].output.row_type;
    if !has_optional_fields(&plan.types, row_type) {
        return Ok(());
    }
    let mut bare = Bare::new(&plan.types, labels, remaining);
    for row in &mut output.rows {
        if let Some(record) = bare.datum(row_type, &row.record)? {
            row.record = record;
        }
    }
    Ok(())
}

fn has_optional_fields(types: &[TypeDef], root: TypeId) -> bool {
    let mut seen = BTreeSet::new();
    let mut pending = vec![root];
    while let Some(ty) = pending.pop() {
        if !seen.insert(ty) {
            continue;
        }
        match &types[ty.0 as usize] {
            TypeDef::Record { fields } => {
                if fields.values().any(|field| field.optional) {
                    return true;
                }
                pending.extend(fields.values().map(|field| field.ty));
            }
            TypeDef::Row { fields } => pending.extend(fields.values().map(|field| field.ty)),
            TypeDef::Array { element } | TypeDef::Set { element } => pending.push(*element),
            TypeDef::Map { key, value } => pending.extend([*key, *value]),
            TypeDef::Optional { value } | TypeDef::Available { value } => pending.push(*value),
            TypeDef::Union { cases } => pending.extend(cases.values().copied()),
            _ => {}
        }
    }
    false
}

/// A shared value and its changed form. Keeping the value here prevents
/// another one from taking its address.
type Shared = (Rc<Value>, Option<Datum>);

struct Bare<'a> {
    types: &'a [TypeDef],
    labels: &'a mut LabelDictionary,
    remaining: &'a mut u64,
    /// The results for values that several places share. A few nested records
    /// can hold one value at exponentially many places.
    shared: BTreeMap<(TypeId, *const Value), Shared>,
}

impl<'a> Bare<'a> {
    fn new(types: &'a [TypeDef], labels: &'a mut LabelDictionary, remaining: &'a mut u64) -> Self {
        Self {
            types,
            labels,
            remaining,
            shared: BTreeMap::new(),
        }
    }

    /// Returns `None` for a value that has the form already.
    fn datum(&mut self, ty: TypeId, value: &Datum) -> Result<Option<Datum>, Refusal> {
        *self.remaining = self.remaining.checked_sub(1).ok_or(Refusal::Limit)?;
        let key = (ty, Rc::as_ptr(&value.value));
        let changed = if let Some((_, changed)) = self.shared.get(&key) {
            changed.clone()
        } else {
            let changed = self
                .data(ty, &value.value)?
                .map(|data| Datum::new(data, value.label.clone()));
            if Rc::strong_count(&value.value) > 1 {
                let entry = (value.value.clone(), changed.clone());
                self.shared.insert(key, entry);
            }
            changed
        };
        Ok(changed.map(|changed| value.with_data(changed)))
    }

    fn list(&mut self, element: TypeId, items: &[Datum]) -> Result<Option<Vec<Datum>>, Refusal> {
        let mut changed = None;
        for (i, item) in items.iter().enumerate() {
            if let Some(item) = self.datum(element, item)? {
                changed.get_or_insert_with(|| items.to_vec())[i] = item;
            }
        }
        Ok(changed)
    }

    fn data(&mut self, ty: TypeId, value: &Value) -> Result<Option<Value>, Refusal> {
        let types = self.types;
        Ok(match (&types[ty.0 as usize], value) {
            (
                TypeDef::Optional { value: ty } | TypeDef::Available { value: ty },
                Value::Some(inner),
            ) => self.datum(*ty, inner)?.map(Value::Some),
            // An optional column of a row keeps its wrapper.
            (_, Value::Some(inner)) => self.datum(ty, inner)?.map(Value::Some),
            (TypeDef::Row { fields }, Value::Record(values)) => {
                let mut changed = None;
                for (&id, value) in values {
                    let Some(field) = fields.get(&FieldId(id)) else {
                        continue;
                    };
                    if let Some(value) = self.datum(field.ty, value)? {
                        changed
                            .get_or_insert_with(|| values.clone())
                            .insert(id, value);
                    }
                }
                changed.map(Value::Record)
            }
            (TypeDef::Record { fields }, Value::Record(values)) => {
                let mut changed = None;
                for (id, value) in values {
                    let Some(field) = fields.get(id) else {
                        continue;
                    };
                    let wrapped = matches!(types[field.ty.0 as usize], TypeDef::Optional { .. });
                    let next = match &*value.value {
                        Value::Some(inner) if field.optional && !wrapped => {
                            let next = self.datum(field.ty, inner)?;
                            let mut next = next.unwrap_or_else(|| inner.clone());
                            next.label = join(self.labels, &next.label, &value.label)?;
                            Some(next)
                        }
                        _ => self.datum(field.ty, value)?,
                    };
                    if let Some(next) = next {
                        changed
                            .get_or_insert_with(|| values.clone())
                            .insert(*id, next);
                    }
                }
                changed.map(Value::Record)
            }
            (TypeDef::Union { cases }, Value::Union { tag, payload }) => {
                let ty = cases.get(tag).ok_or(Refusal::InvalidInput)?;
                self.datum(*ty, payload)?
                    .map(|payload| Value::Union { tag: *tag, payload })
            }
            (TypeDef::Array { element }, Value::Array(items)) => {
                self.list(*element, items)?.map(Value::Array)
            }
            (TypeDef::Set { element }, Value::Set(items)) => {
                self.list(*element, items)?.map(Value::Set)
            }
            (TypeDef::Map { key, value }, Value::Map(entries)) => {
                let mut changed = None;
                for (i, (k, v)) in entries.iter().enumerate() {
                    let next = (self.datum(*key, k)?, self.datum(*value, v)?);
                    if let (None, None) = next {
                        continue;
                    }
                    let entry = &mut changed.get_or_insert_with(|| entries.clone())[i];
                    entry.0 = next.0.unwrap_or_else(|| k.clone());
                    entry.1 = next.1.unwrap_or_else(|| v.clone());
                }
                changed.map(Value::Map)
            }
            _ => None,
        })
    }
}

/// The rows that one projected list can hold.
pub const MAX_ROWS: usize = commonfabric_core_oplib::collections::MAX_ELEMENTS;

/// Select columns before transferring a row. Membership and ordering are
/// observations even when the selected window is empty.
pub fn result(
    shape: &MemberResult,
    output: &QueryOutput,
    floor: Option<&TimedLabel>,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<Datum, Refusal> {
    let result = window_result(shape, output, floor, labels, remaining, None)?;
    Ok(wrap(shape, result))
}

/// The label of a failure to make a value from `output`: everything that was
/// counted. That is the rows, and their `contents` if the count reached them, or
/// only their `column` where the value is made from that.
pub fn failure_label(
    column: Option<FieldId>,
    output: &QueryOutput,
    floor: Option<&TimedLabel>,
    contents: bool,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    let mut label = output.existence.clone();
    if let Some(floor) = floor {
        label = join(labels, &label, floor)?;
    }
    for row in &output.rows {
        label = join(labels, &label, &row.record.label)?;
    }
    if !contents {
        return Ok(label);
    }
    let read = output.rows.iter().filter_map(|row| match column {
        Some(column) => row.field(column).ok(),
        None => Some(&row.record),
    });
    join_labels(label, read, labels).map_err(|_| Refusal::Refused)
}

/// Converts the column of a singleton export that another host evaluated.
/// A sequence needs the provider's rows.
pub fn column(
    shape: &MemberResult,
    value: &Datum,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<Datum, Refusal> {
    if shape.sequence {
        return Err(Refusal::InvalidInput);
    }
    let value = translate(value, &shape.value, labels, remaining)?;
    Ok(wrap(shape, value))
}

fn wrap(shape: &MemberResult, value: Datum) -> Datum {
    if !shape.wrap || matches!(*value.value, Value::Reason(_)) {
        return value;
    }
    let label = value.label.clone();
    Datum::new(Value::Some(value), label)
}

fn window_result(
    shape: &MemberResult,
    output: &QueryOutput,
    floor: Option<&TimedLabel>,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
    window: Option<&Window<'_>>,
) -> Result<Datum, Refusal> {
    let mut membership = output.existence.clone();
    if let Some(floor) = floor {
        membership = join(labels, &membership, floor)?;
    }
    if window.is_none() && output.rows.len() > MAX_ROWS {
        return Err(Refusal::Limit);
    }
    let mut failed = None;
    let mut values =
        Vec::with_capacity(window.map_or(output.rows.len(), |w| w.count.min(output.rows.len())));
    for row in &output.rows {
        membership = join(labels, &membership, &row.record.label)?;
        *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
        let missing;
        let source = match shape.column {
            Some(field) => match row.field(field) {
                Ok(value) => value,
                Err(Refusal::Missing)
                    if matches!(
                        shape.value,
                        Translation::Optional(_) | Translation::OptionalColumn(_)
                    ) =>
                {
                    missing = Datum::new(Value::Undefined, row.record.label.clone());
                    &missing
                }
                Err(error) => return Err(error),
            },
            None => &row.record,
        };
        if let Value::Reason(reason) = *source.value
            && (shape.sequence || window.is_some())
        {
            membership = join(labels, &membership, &source.label)?;
            failed = failed.or(Some(reason));
            continue;
        }
        if let Some(w) = window {
            if !shape.sequence {
                let (Value::Array(items), [_]) = (&*source.value, output.rows.as_slice()) else {
                    return Err(Refusal::InvalidInput);
                };
                membership = join(labels, &membership, &source.label)?;
                let element = match &shape.value {
                    Translation::Array(element) => &**element,
                    Translation::Copy => &Translation::Copy,
                    _ => return Err(Refusal::InvalidInput),
                };
                for item in items {
                    *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
                    match w.include(item, element, &mut membership, labels, remaining)? {
                        Ok(true) if values.len() < w.count => {
                            values.push(translate(item, element, labels, remaining)?);
                        }
                        Ok(_) => {}
                        Err(reason) => failed = failed.or(Some(reason)),
                    }
                }
                break;
            }
            match w.include(source, &shape.value, &mut membership, labels, remaining)? {
                Ok(true) if values.len() < w.count => {}
                Ok(_) => continue,
                Err(reason) => {
                    failed = failed.or(Some(reason));
                    continue;
                }
            }
        }
        let mut value = translate(source, &shape.value, labels, remaining)?;
        value.label = join(labels, &value.label, &row.record.label)?;
        if shape.sequence {
            value.set_occurrence(row.id, values.len() as u64);
        }
        values.push(value);
    }
    // The caller reads the whole list, so each value has the label of all rows.
    for value in &mut values {
        value.label = join(labels, &value.label, &membership)?;
    }
    if shape.sequence || window.is_some() {
        return Ok(Datum::new(list(values, failed), membership));
    }
    if values.len() != 1 {
        return Err(Refusal::InvalidInput);
    }
    values.pop().ok_or(Refusal::Missing)
}

/// A cross-space transfer rebuilds nested values, even where the provider
/// shared a child. Count each occurrence before copying the result.
fn transfer_size(value: &Datum) -> Result<usize, Refusal> {
    use commonfabric_core_oplib::collections::MAX_VALUE_BYTES;
    let mut stack = vec![value];
    let mut bytes = 0;
    while let Some(item) = stack.pop() {
        bytes += item.value.allocation_bytes();
        if item.query_cursor().is_some() {
            bytes += size_of::<crate::runtime::QueryCursor>()
                + size_of::<crate::runtime::QueryOrder>()
                + 4 * size_of::<usize>();
        }
        if bytes > MAX_VALUE_BYTES {
            return Err(Refusal::Limit);
        }
        stack.extend(item.value.children());
    }
    Ok(bytes)
}

impl QuerySource {
    pub fn new(
        plan: Rc<dyn SourcePlan>,
        world: World,
        session: Session,
        labels: Option<LabelDictionary>,
        audience: TimedLabel,
    ) -> Self {
        Self {
            plan,
            world,
            session,
            labels: labels.map(RefCell::new),
            audience,
            indexes: Default::default(),
        }
    }

    /// Returns the space of the first withheld member this source has read.
    pub(crate) fn withheld_read(&self) -> Option<crate::runtime::WithheldSource> {
        self.world.withheld.read()
    }

    /// Evaluates a query of another instance for the reader, who pays for it
    /// whether or not it fails.
    pub(crate) fn call(
        &self,
        reader: &Evaluator<'_>,
        contract: &MinimumInterface,
        member: Member,
        args: &[Datum],
        labels: &mut LabelDictionary,
        remaining: &mut u64,
    ) -> Result<(Datum, usize), FailedRead> {
        if reader.session.principal_key() != self.session.principal_key()
            || args
                .iter()
                .any(|a| cfc::readable(a, reader.session.clearance(), labels) != Ok(true))
        {
            return Err(Refusal::Refused.into());
        }
        let plan = self.plan.plan();
        let (shape, argument, window) = match member {
            Member::Method(id) => {
                let query = &contract.queries[&id];
                let binding = reader
                    .plan
                    .member_query(query, &plan)
                    .ok_or(Refusal::InvalidInput)?;
                let [parameter] = query.parameters.as_slice() else {
                    return Err(Refusal::InvalidInput);
                };
                let changed = Bare::new(&reader.plan.types, labels, remaining)
                    .datum(parameter.ty, &args[0])?;
                let argument = changed.as_ref().unwrap_or(&args[0]);
                let argument = translate(argument, &binding.argument, labels, remaining)?;
                (binding.result, Some(argument), None)
            }
            Member::Window(id) => {
                let shape = reader
                    .plan
                    .array_result(&contract.outputs[&id], &plan)
                    .ok_or(Refusal::InvalidInput)?;
                (shape, None, Some(Window::new(args)?))
            }
        };
        let view = &plan.views[&shape.view];
        let floor = match view.label {
            LabelExpr::Declared { policy } => {
                Some(self.world.policies.get(&policy).ok_or(Refusal::Refused)?)
            }
            _ => None,
        };
        let mut evaluate = |argument: Option<Datum>, dictionary: &mut LabelDictionary| {
            let mut counters = EvalCounters::default();
            // A reader that goes on past a failed value reads the reasons
            // here too.
            let result = Evaluator {
                isolated: reader.isolated,
                provider_indexes: Some(Lookup {
                    query: view.query,
                    plan: &plan,
                    world: &self.world,
                    session: &self.session,
                    indexes: &self.indexes,
                }),
                ..Evaluator::new(
                    &plan,
                    &self.world,
                    &self.session,
                    self.plan.identity().unwrap_or(reader.identity),
                    &Default::default(),
                    &Default::default(),
                )
            }
            .query(
                view.query,
                argument.as_slice(),
                dictionary,
                *remaining,
                &mut counters,
            );
            *remaining = remaining.saturating_sub(counters.fuel_used);
            let mut output = match result {
                Ok(output) => output,
                Err(refusal) => {
                    let observed = counters.query_fault_label.clone();
                    let failed = counters
                        .take_failure_or_bound()
                        .filter(|_| reader.isolated && refusal != Refusal::Limit);
                    let label = failed.as_ref().map(|value| value.label.clone());
                    let label = label.or(observed).map(|label| match floor {
                        Some(floor) => join(dictionary, &label, floor),
                        None => Ok(label),
                    });
                    return match (failed, label.transpose()) {
                        (Some(mut value), Ok(Some(label))) => {
                            value.label = label;
                            Ok((value, 0))
                        }
                        (_, label) => Err(FailedRead { refusal, label }),
                    };
                }
            };
            let bare = bare_fields(
                plan.executable(),
                view.query,
                &mut output,
                dictionary,
                remaining,
            );
            bare.map_err(|refusal| {
                let label = failure_label(None, &output, floor, true, dictionary);
                FailedRead::after(refusal, label)
            })?;
            window_result(
                &shape,
                &output,
                floor,
                dictionary,
                remaining,
                window.as_ref(),
            )
            .and_then(|answer| {
                let bytes = transfer_size(&answer)?;
                Ok((answer, bytes))
            })
            .map_err(|refusal| {
                let contents = window.is_some() || output.rows.len() <= MAX_ROWS;
                let label = failure_label(shape.column, &output, floor, contents, dictionary);
                FailedRead::after(refusal, label)
            })
        };
        let (value, bytes) = if let Some(source) = &self.labels {
            let mut dictionary = source.try_borrow_mut().map_err(|_| Refusal::Limit)?;
            let arg = argument
                .as_ref()
                .map(|value| crate::across::transfer(value, labels, &mut dictionary))
                .transpose()?;
            evaluate(arg, &mut dictionary)
                .and_then(|(value, bytes)| {
                    transfer_observing(&value, &dictionary, labels, &self.audience)
                        .map(|value| (value, bytes))
                        .map_err(|refusal| {
                            FailedRead::after(refusal, read_label(&value, &mut dictionary))
                        })
                })
                .map_err(|failed| failed.across(&dictionary, labels, &self.audience))?
        } else {
            evaluate(argument, labels)?
        };
        if cfc::readable(&value, reader.session.clearance(), labels) != Ok(true) {
            let label = read_label(&value, labels);
            return Err(FailedRead::after(Refusal::Refused, label));
        }
        Ok((value, bytes))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{Atom, Clearance, MemoPosition, make_principal};
    use commonfabric_core_verify::MemberColumn;

    #[test]
    fn an_optional_array_column_distinguishes_absence_from_a_present_empty_array() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let shape = MemberResult {
            view: ViewId(0),
            sequence: false,
            wrap: false,
            column: Some(FieldId(7)),
            value: Translation::OptionalColumn(Box::new(Translation::Copy)),
        };
        for present in [false, true] {
            let mut fields = PlanTable::new();
            if present {
                fields.insert(7, Datum::new(Value::Array(vec![]), public.clone()));
            }
            let output = QueryOutput {
                rows: vec![OutputRow {
                    id: Id::from_bytes([1; 32]),
                    record: Datum::new(Value::Record(fields), public.clone()),
                    order: Rc::new(crate::runtime::QueryOrder::Ordinal(0)),
                }],
                existence: public.clone(),
                cursors: Default::default(),
            };
            assert!(matches!(
                result(&shape, &output, None, &mut labels, &mut 0),
                Err(Refusal::Limit)
            ));
            let projected = result(&shape, &output, None, &mut labels, &mut 10).unwrap();
            if present {
                assert!(
                    matches!(&*projected.value,Value::Some(v) if matches!(&*v.value,Value::Array(a) if a.is_empty()))
                );
            } else {
                assert!(matches!(&*projected.value, Value::Undefined));
            }
        }
    }

    // Storage has the bare value or no field where a pattern computes `Some`
    // or `Undefined`. The label of each part survives the selection.
    #[test]
    fn a_selected_record_keeps_absent_fields_and_the_label_of_each_value() {
        use commonfabric_core_kernel::{IntegrityAtom, Label};
        let mut labels = LabelDictionary::new();
        let mut label = |reader: &str, authored: bool| {
            let represents = IntegrityAtom::RepresentsPrincipal {
                subject: reader.into(),
            };
            let author = IntegrityAtom::AuthoredBy {
                sender: reader.into(),
                message_id: None,
            };
            let mut integrity = vec![represents];
            integrity.extend(authored.then_some(author));
            let confidentiality = vec![vec![Atom::User(reader.into())]];
            labels
                .intern(Label {
                    confidentiality,
                    integrity,
                })
                .unwrap()
        };
        let [whole, presence, inner, load, dropped] =
            ["whole", "presence", "inner", "load", "dropped"].map(|name| label(name, true));
        let bare_whole = label("whole", false);
        let joined = labels.join_ids(&inner, &presence).unwrap();
        let bare_joined = labels.without_authorship(&joined).unwrap();
        let bare_inner = labels.without_authorship(&inner).unwrap();
        let record = |fields: Vec<(u32, Datum)>, label: &TimedLabel| {
            Datum::new(Value::Record(fields.into_iter().collect()), label.clone())
        };
        let column = |source, target, optional, value| MemberColumn {
            source,
            target,
            optional,
            value,
        };
        let shape = Translation::Record(vec![column(1, 0, false, Translation::Copy)]);
        let shape = Translation::Record(vec![column(3, 0, true, shape)]);
        let field = |ty, optional| FieldType {
            ty: TypeId(ty),
            optional,
            requires_integrity: None,
        };
        let types = [
            TypeDef::Int,
            TypeDef::Record {
                fields: [(0, field(0, false)), (1, field(0, false))].into(),
            },
            TypeDef::Record {
                fields: [(3, field(1, true)), (4, field(0, true))].into(),
            },
        ];
        assert!(has_optional_fields(&types, TypeId(2)));
        assert!(!has_optional_fields(&types, TypeId(1)));
        let int = |n, label: &TimedLabel| Datum::new(Value::Int(n), label.clone());
        let held = |label| record(vec![(0, int(9, &dropped)), (1, int(7, &load))], label);
        let selected = |label| record(vec![(0, int(7, &load))], label);
        let absent = Datum::new(Value::Undefined, presence.clone());
        let computed = Datum::new(Value::Some(held(&inner)), presence.clone());
        for (given, input, read) in [
            (None, None, None),
            (Some(absent.clone()), None, Some(absent)),
            (Some(held(&inner)), None, Some(selected(&bare_inner))),
            (
                Some(computed),
                Some(held(&joined)),
                Some(selected(&bare_joined)),
            ),
        ] {
            let source = |v: Option<Datum>| {
                let field = v.map(|v| (3, v)).into_iter();
                record(field.chain([(4, int(5, &dropped))]).collect(), &whole)
            };
            // Only a computed value that is present changes.
            let given = source(given);
            let changed = Bare::new(&types, &mut labels, &mut 20)
                .datum(TypeId(2), &given)
                .unwrap();
            assert_eq!(changed, input.map(|v| source(Some(v))));
            let expected = read.map(|v| (0, v)).into_iter().collect();
            let expected = record(expected, &bare_whole);
            for input in [Some(given), changed].into_iter().flatten() {
                let result = translate(&input, &shape, &mut labels, &mut 20).unwrap();
                assert_eq!(result, expected);
            }
        }
    }

    // Forty records hold the first one at 2^40 places.
    #[test]
    fn a_value_that_many_places_share_is_changed_once() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let new = |value| Datum::new(value, public.clone());
        let field = |ty, optional| FieldType {
            ty: TypeId(ty),
            optional,
            requires_integrity: None,
        };
        let mut types = vec![
            TypeDef::Int,
            TypeDef::Record {
                fields: [(0, field(0, true))].into(),
            },
        ];
        let some = new(Value::Some(new(Value::Int(7))));
        let mut value = new(Value::Record([(0, some)].into()));
        for ty in 1..=40 {
            types.push(TypeDef::Record {
                fields: [(0, field(ty, false)), (1, field(ty, false))].into(),
            });
            value = new(Value::Record([(0, value.clone()), (1, value)].into()));
        }
        // The outer record, two places in each of forty, and the number.
        let mut change = |mut remaining| {
            Bare::new(&types, &mut labels, &mut remaining).datum(TypeId(41), &value)
        };
        assert!(matches!(change(81), Err(Refusal::Limit)));
        let mut value = change(82).unwrap().unwrap();
        for _ in 1..=40 {
            let Value::Record(fields) = &*value.value else {
                panic!("not a record");
            };
            assert!(Rc::ptr_eq(&fields[&0].value, &fields[&1].value));
            let next = fields[&0].clone();
            value = next;
        }
        assert_eq!(value, new(Value::Record([(0, new(Value::Int(7)))].into())));
    }

    #[test]
    fn an_absent_value_counts_whether_or_not_its_field_is_present() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let shape = Translation::Record(vec![MemberColumn {
            source: 3,
            target: 0,
            optional: true,
            value: Translation::Copy,
        }]);
        let present = (3, Datum::new(Value::Undefined, public.clone()));
        for fields in [[].into(), [present].into()] {
            let record = Datum::new(Value::Record(fields), public.clone());
            assert!(matches!(
                translate(&record, &shape, &mut labels, &mut 1),
                Err(Refusal::Limit)
            ));
            assert!(translate(&record, &shape, &mut labels, &mut 2).is_ok());
        }
    }

    #[test]
    fn a_record_that_can_be_null_keeps_the_label_of_each_part() {
        use commonfabric_core_kernel::Label;
        let mut labels = LabelDictionary::new();
        let mut label = |reader: &str| {
            let confidentiality = vec![vec![Atom::User(reader.into())]];
            let label = Label {
                confidentiality,
                integrity: vec![],
            };
            labels.intern(label).unwrap()
        };
        let [whole, inner, number] = ["whole", "inner", "number"].map(&mut label);
        let shape = Translation::Record(vec![MemberColumn {
            source: 1,
            target: 0,
            optional: false,
            value: Translation::Copy,
        }]);
        let shape = Translation::Union([(0, Translation::Copy), (1, shape)].into());
        let case = |tag, value| {
            let payload = Datum::new(value, inner.clone());
            Datum::new(Value::Union { tag, payload }, whole.clone())
        };
        let record = |fields: &[(u32, i64)]| {
            let datum = |n| Datum::new(Value::Int(n), number.clone());
            Value::Record(fields.iter().map(|&(id, n)| (id, datum(n))).collect())
        };
        let wide = record(&[(0, 9), (1, 7)]);
        for (given, expected) in [
            (case(0, Value::Null), Ok(case(0, Value::Null))),
            (case(1, wide.clone()), Ok(case(1, record(&[(0, 7)])))),
            (case(2, wide), Err(Refusal::InvalidInput)),
        ] {
            let result = translate(&given, &shape, &mut labels, &mut 20);
            assert_eq!(result, expected);
        }
    }

    #[test]
    fn a_map_keeps_its_keys_and_translates_each_value() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let shape = Translation::OptionalColumn(Box::new(Translation::Copy));
        let shape = Translation::Map(Box::new(shape));
        let datum = |value| Datum::new(value, public.clone());
        let map = datum(Value::Map(vec![(
            datum(Value::Int(3)),
            datum(Value::Int(7)),
        )]));
        assert!(matches!(
            translate(&map, &shape, &mut labels, &mut 2),
            Err(Refusal::Limit)
        ));
        let read = translate(&map, &shape, &mut labels, &mut 3).unwrap();
        let present = datum(Value::Some(datum(Value::Int(7))));
        assert_eq!(
            *read.value,
            Value::Map(vec![(datum(Value::Int(3)), present)])
        );
    }

    #[test]
    fn a_failed_window_leaves_the_label_of_the_whole_array() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let confidentiality = vec![vec![Atom::User("alice".into())]];
        let integrity = vec![];
        let label = commonfabric_core_kernel::Label {
            confidentiality,
            integrity,
        };
        let private = labels.intern(label).unwrap();
        let too_large = MAX_VALUE_BYTES / 3 + 1;
        // Three items with this many bytes each, the fuel, and what is read.
        for (count, bytes, fuel, read) in [
            (3, 4, 3, None),
            (3, 4, 2, Some(Some(&private))),
            (3, too_large, 3, Some(Some(&private))),
            // The arguments alone decide this.
            (-1, 4, 3, Some(None)),
        ] {
            let text = Value::Text("x".repeat(bytes).as_str().into());
            let item = Datum::new(text, private.clone());
            let array = Datum::new(Value::Array(vec![item; 3]), public.clone());
            let count = [Datum::new(Value::Int(count), public.clone())];
            let failed = window(&array, &count, &mut labels, &mut { fuel }).err();
            let label = failed.map(|failed| failed.label.unwrap());
            assert_eq!(label.as_ref().map(Option::as_ref), read);
        }
    }

    #[test]
    fn a_failure_to_make_one_column_has_the_label_of_that_column() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let [first, second] = ["alice", "bob"].map(|name| {
            let label = commonfabric_core_kernel::Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                integrity: vec![],
            };
            labels.intern(label).unwrap()
        });
        let text = |label: &TimedLabel| Datum::new(Value::Text("".into()), label.clone());
        let fields = [(1, text(&first)), (2, text(&second))].into();
        let output = QueryOutput {
            rows: vec![OutputRow {
                id: Id::from_bytes([1; 32]),
                record: Datum::new(Value::Record(fields), public.clone()),
                order: Rc::new(crate::runtime::QueryOrder::Ordinal(0)),
            }],
            existence: public,
            cursors: Default::default(),
        };
        let both = labels.join_ids(&first, &second).unwrap();
        for (column, expected) in [(Some(FieldId(1)), first), (None, both)] {
            let label = failure_label(column, &output, None, true, &mut labels);
            assert_eq!(label, Ok(expected));
        }
    }

    #[test]
    fn a_reader_pays_for_a_query_of_another_instance_that_fails() {
        let verified = |source: &str| {
            let CompileResponse::Analyzed {
                executable: Some(compiled),
                ..
            } = compile_in_process(&CompileRequest {
                entry: "main.ts".into(),
                modules: [("main.ts".into(), source.into())].into(),
                lock: None,
                edits: Default::default(),
                lock_mode: LockMode::Init,
                limits: Default::default(),
            })
            else {
                panic!("{source}")
            };
            let (_, hash) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
            let plan = commonfabric_core_verify::InstalledPlan::install(&compiled.plan_bytes, hash);
            Rc::new(plan.unwrap())
        };
        let provider = verified(
            r#"import {pattern, type PatternState} from "@commonfabric/pattern-language";
const count = (text: string): number => {
  let n = 0;
  for (const word of text.split(" ")) n += word.length;
  return n;
};
const check = (n: number): void => { if (n > 6) throw new Error("long"); };
export const Page = pattern((s: PatternState<{title: string}>) => ({
  detail: (q: {text: string}) => { check(count(q.text)); return {text: q.text}; },
}));"#,
        );
        let reader = verified(
            r#"import {pattern, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Card = {detail: (q: {text: string}) => {text: string}};
export const Page = pattern((s: PatternState<{card: InstanceRef<Card>}>) => ({
  shown: s.card.detail({text: "a b c d"}).text,
}));"#,
        );
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let session = Session::authenticated(
            "reader".into(),
            public.clone(),
            Clearance::new(
                &make_principal(0, &[Atom::User("reader".into())]),
                &[],
                MemoPosition::default(),
            ),
            vec![1],
            vec![],
            0,
        );
        let identity = SpaceIdentity::new(&[7; 32]);
        let source = QuerySource::new(
            provider,
            World::default(),
            session.clone(),
            None,
            public.clone(),
        );
        let reader = reader.verified();
        let contract = reader.interface.requires.values().next().unwrap();
        let method = *contract.queries.keys().next().unwrap();
        let world = World::default();
        let (bindings, authority) = Default::default();
        let private = labels
            .intern(commonfabric_core_kernel::Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                integrity: vec![],
            })
            .unwrap();
        // A rule of the reader is not isolated.
        let mut call = |text: &str, isolated: bool| {
            let text = Datum::new(Value::Text(text.into()), private.clone());
            let args = [Datum::new(
                Value::Record([(0, text)].into()),
                public.clone(),
            )];
            let mut fuel = 1_000_000;
            let evaluator = Evaluator {
                isolated,
                ..Evaluator::new(&reader, &world, &session, &identity, &bindings, &authority)
            };
            let answer = source.call(
                &evaluator,
                contract,
                Member::Method(method),
                &args,
                &mut labels,
                &mut fuel,
            );
            let failure = match answer {
                Ok((value, _)) => value.reason().map(|_| value.label),
                Err(failed) => {
                    assert_eq!(failed.refusal, Refusal::Refused);
                    failed.label.unwrap()
                }
            };
            (failure, 1_000_000 - fuel)
        };
        for isolated in [true, false] {
            let (failure, answered) = call("a b c d", isolated);
            assert_eq!(failure, None);
            // It throws after the same work on longer words.
            let (failure, spent) = call("aa bb cc dd", isolated);
            assert_eq!(failure.as_ref(), Some(&private));
            assert!(spent * 2 > answered, "{spent} of {answered}");
        }
    }

    #[test]
    fn a_column_from_another_host_is_converted_and_one_row_is_not_a_list() {
        let mut labels = LabelDictionary::new();
        let mut shape = MemberResult {
            view: ViewId(0),
            sequence: false,
            wrap: true,
            column: Some(FieldId(7)),
            value: Translation::Copy,
        };
        let list = Datum::new(Value::Array(vec![]), labels.public());
        let value = column(&shape, &list, &mut labels, &mut 1_000).unwrap();
        assert!(matches!(&*value.value, Value::Some(inner) if *inner == list));

        shape.sequence = true;
        assert!(matches!(
            column(&shape, &list, &mut labels, &mut 1_000),
            Err(Refusal::InvalidInput)
        ));
    }

    #[test]
    fn the_provider_seeks_only_the_callers_matching_rows() {
        let source = r#"
import {pattern,type PatternState,type PerUser,type Default} from "@commonfabric/pattern-language";
type State={items:PerUser<Default<{repo:string}[],[]>>};
export const Store=pattern((s:PatternState<State>)=>({
    all:s.items.map(r=>({repo:r.repo})),
    byRepo:(q:{repo:string})=>s.items.filter(r=>r.repo===q.repo).map(r=>r.repo)
}));
"#;
        let response = compile_in_process(&CompileRequest {
            entry: "main.ts".into(),
            modules: [("main.ts".into(), source.into())].into(),
            lock: None,
            edits: Default::default(),
            lock_mode: LockMode::Init,
            limits: Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}");
        };
        let (plan, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let view_id = |name: &str| {
            *plan
                .interface
                .outputs
                .iter()
                .find(|(_, o)| o.name.current.index_key() == name.as_bytes())
                .unwrap()
                .0
        };
        let query = plan.views[&view_id("byRepo")].query;
        let all = view_id("all");
        let response=compile_in_process(&CompileRequest{
            entry:"main.ts".into(),
            modules:[("main.ts".into(),r#"
import {pattern,type PatternState,type InstanceRef} from "@commonfabric/pattern-language";
type Store=InstanceRef<{all:{repo:string}[]}>;
export const Reader=pattern((s: PatternState<{store:Store}>)=>({first:s.store.all.filter(r=>r.repo==="match").slice(0,2)}));
"#.into())].into(),
            lock:None,edits:Default::default(),lock_mode:LockMode::Init,limits:Default::default(),
        });
        let CompileResponse::Analyzed {
            executable: Some(compiled),
            ..
        } = response
        else {
            panic!("{response:?}")
        };
        let (reader, _) = decode_hashed_executable(&compiled.plan_bytes).unwrap();
        let reader = commonfabric_core_verify::verify_plan(&reader).unwrap();
        let field = reader
            .interface
            .requires
            .values()
            .next()
            .unwrap()
            .outputs
            .values()
            .next()
            .unwrap();
        let shape = reader.array_result(field, &verified).unwrap();
        let mut previous_size = None;
        let (relation, key) = commonfabric_core_verify::member_lookup(&plan, query).unwrap();
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let session = Session::authenticated(
            "reader".into(),
            public.clone(),
            Clearance::new(
                &make_principal(0, &[Atom::User("reader".into())]),
                &[],
                MemoPosition::default(),
            ),
            vec![1],
            vec![],
            0,
        );
        let identity = SpaceIdentity::new(&[7; 32]);
        let text = |s: &str| Datum::new(Value::Text(s.into()), public.clone());
        let own = labels
            .intern(commonfabric_core_kernel::Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                integrity: vec![],
            })
            .unwrap();
        for (n, class) in [(100u64, &public), (10_000, &public), (100, &own)] {
            let mut world = World::default();
            world.existence.insert(relation, public.clone());
            world
                .field_labels
                .insert((relation, key.field), class.clone());
            for i in 0..n {
                let mut bytes = [0; 32];
                bytes[..8].copy_from_slice(&i.to_be_bytes());
                let id = RowKey {
                    relation,
                    id: Id::from_bytes(bytes),
                };
                let word = if i < 3 { "match" } else { "unrelated" };
                world.rows.insert(
                    id.clone(),
                    crate::Row {
                        existence: public.clone(),
                        fields: [(
                            key.field,
                            Datum::new(Value::Text(word.into()), class.clone()),
                        )]
                        .into(),
                    },
                );
                world.row_order.insert(id.clone(), (n - i, public.clone()));
                world
                    .partitions
                    .insert(id, vec![if i == 0 { 2 } else { 1 }]);
            }
            let indexes = RefCell::new(crate::runtime::ProviderIndexes::default());
            // The first caller can run out of fuel building the range. The
            // same snapshot must still offer a seek to a later caller.
            let mut counts = EvalCounters::default();
            assert!(
                indexes
                    .borrow_mut()
                    .candidates(
                        &Evaluator::new(
                            &verified,
                            &world,
                            &session,
                            &identity,
                            &Default::default(),
                            &Default::default()
                        ),
                        (relation, key.field),
                        &text("match"),
                        &mut counts,
                        n * 64,
                        &mut labels
                    )
                    .is_none()
            );
            assert_eq!(counts.index_rows, 1);

            let mut read = |needle: &str, indexed: bool| {
                let args = [Datum::new(
                    Value::Record([(0, text(needle))].into()),
                    public.clone(),
                )];
                let mut counts = EvalCounters::default();
                let output = Evaluator {
                    provider_indexes: indexed.then_some(Lookup {
                        query,
                        plan: &verified,
                        world: &world,
                        session: &session,
                        indexes: &indexes,
                    }),
                    ..Evaluator::new(
                        &verified,
                        &world,
                        &session,
                        &identity,
                        &Default::default(),
                        &Default::default(),
                    )
                }
                .query(query, &args, &mut labels, 100_000_000, &mut counts)
                .unwrap();
                let data = output
                    .rows
                    .into_iter()
                    .map(|r| (r.id, r.record))
                    .collect::<Vec<_>>();
                ((output.existence, data), counts)
            };
            let (expected, full) = read("match", false);
            assert_eq!(expected.1.len(), 2);
            assert_eq!(full.rows_scanned, n - 1);
            let (cold, build) = read("match", true);
            assert_eq!(cold, expected);
            assert_eq!(build.index_rows, n - 1);
            let (warm, seek) = read("match", true);
            assert_eq!(warm, expected);
            assert_eq!(
                (seek.lookups, seek.index_rows, seek.rows_scanned),
                (1, 0, 2)
            );
            let (empty, miss) = read("missing", true);
            assert_eq!(empty, read("missing", false).0);
            assert_eq!((miss.index_rows, miss.rows_scanned), (0, 1));
            // The caller does not read the rows that the seek left out, but
            // its answer depends on them.
            assert_eq!([&empty.0, &warm.0], [class; 2]);

            // A source with no eligible key still scans, but membership and
            // predicate checks precede the transfer of the projected prefix.
            let mut scan = EvalCounters::default();
            let output = Evaluator::new(
                &verified,
                &world,
                &session,
                &identity,
                &Default::default(),
                &Default::default(),
            )
            .query(
                plan.views[&all].query,
                &[],
                &mut labels,
                100_000_000,
                &mut scan,
            )
            .unwrap();
            assert_eq!(scan.rows_scanned, n - 1);
            let window = Window {
                count: 2,
                filter: Some((0, &Text::from("match"))),
            };
            let selected = window_result(
                &shape,
                &output,
                None,
                &mut labels,
                &mut 100_000_000,
                Some(&window),
            )
            .unwrap();
            let bytes = transfer_size(&selected).unwrap();
            assert_eq!(*previous_size.get_or_insert(bytes), bytes);
            let received =
                crate::across::transfer(&selected, &labels, &mut LabelDictionary::new()).unwrap();
            let Value::Array(items) = &*received.value else {
                panic!()
            };
            assert_eq!(items.len(), 2);
            let ids = items
                .iter()
                .map(|item| item.query_cursor().unwrap().id)
                .collect::<Vec<_>>();
            assert_eq!(ids, expected.1.iter().map(|v| v.0).collect::<Vec<_>>());
            assert_ne!(ids[0], ids[1]);
            let list_ids = |array: &Datum| {
                QueryOutput::array_rows(&identity, Id::from_bytes([1; 32]), InputId(1), array, true)
                    .unwrap()
                    .rows
                    .into_iter()
                    .map(|r| r.id)
                    .collect::<Vec<_>>()
            };
            let before = list_ids(&received);
            let after = list_ids(&Datum::new(
                Value::Array(items.iter().rev().cloned().collect()),
                received.label.clone(),
            ));
            assert_ne!(before[0], before[1]);
            assert_eq!(after, [before[1], before[0]]);
            let private = labels
                .intern(commonfabric_core_kernel::Label {
                    confidentiality: vec![vec![Atom::User("other".into())]],
                    integrity: vec![],
                })
                .unwrap();
            for row in world.rows.values_mut() {
                row.fields.get_mut(&key.field).unwrap().label = private.clone();
            }
            let mut fresh = crate::runtime::ProviderIndexes::default();
            let mut counts = EvalCounters::default();
            assert!(
                fresh
                    .candidates(
                        &Evaluator::new(
                            &verified,
                            &world,
                            &session,
                            &identity,
                            &Default::default(),
                            &Default::default()
                        ),
                        (relation, key.field),
                        &text("match"),
                        &mut counts,
                        100_000_000,
                        &mut labels
                    )
                    .is_none()
            );
            assert_eq!(counts.index_rows, 1);
        }
    }

    #[test]
    fn each_value_of_a_list_has_the_label_of_all_its_rows() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let own = labels
            .intern(commonfabric_core_kernel::Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                integrity: vec![],
            })
            .unwrap();
        let row = |label: &TimedLabel| OutputRow {
            id: Id::from_bytes([1; 32]),
            record: Datum::new(Value::Text("a".into()), label.clone()),
            order: std::rc::Rc::new(crate::runtime::QueryOrder::Ordinal(0)),
        };
        let output = QueryOutput {
            existence: own.clone(),
            rows: vec![row(&public), row(&own)],
            cursors: Default::default(),
        };
        let shape = MemberResult {
            view: ViewId(0),
            column: None,
            value: Translation::Copy,
            sequence: true,
            wrap: false,
        };
        let list = result(&shape, &output, None, &mut labels, &mut 100).unwrap();
        let Value::Array(values) = &*list.value else {
            panic!("{list:?}");
        };
        let found: Vec<_> = values.iter().map(|value| &value.label).collect();
        assert_eq!((&list.label, found), (&own, vec![&own, &own]));

        // A window compares every row, or every item of one stored array, to
        // select its values.
        let record = |label: &TimedLabel| {
            let text = Datum::new(Value::Text("a".into()), label.clone());
            Datum::new(Value::Record([(0, text)].into()), label.clone())
        };
        let records = [&public, &own].map(record);
        let listed = QueryOutput {
            existence: public.clone(),
            rows: records
                .iter()
                .map(|record| OutputRow {
                    record: record.clone(),
                    ..row(&public)
                })
                .collect(),
            cursors: Default::default(),
        };
        let array = Datum::new(Value::Array(records.into()), public.clone());
        let stored = QueryOutput {
            existence: public.clone(),
            rows: vec![OutputRow {
                record: Datum::new(Value::Record([(7, array)].into()), public.clone()),
                ..row(&public)
            }],
            cursors: Default::default(),
        };
        let column = MemberResult {
            view: ViewId(0),
            column: Some(FieldId(7)),
            value: Translation::Array(Box::new(Translation::Copy)),
            sequence: false,
            wrap: false,
        };
        let window = Window {
            count: 1,
            filter: Some((0, &Text::from("a"))),
        };
        for (shape, output) in [(&shape, &listed), (&column, &stored)] {
            let list =
                window_result(shape, output, None, &mut labels, &mut 100, Some(&window)).unwrap();
            let Value::Array(values) = &*list.value else {
                panic!("{list:?}");
            };
            let found: Vec<_> = values.iter().map(|value| &value.label).collect();
            assert_eq!((&list.label, found), (&own, vec![&own]));
        }
    }
}
