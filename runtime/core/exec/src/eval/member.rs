//! A provider query runs at the reader's pinned source position. Arguments
//! and results cross a dictionary boundary independently.

use super::*;
use crate::{Reference, Row, across::transfer_observing, runtime::join_nested_labels};
use commonfabric_core_ir::identity::{Cause, Derivation, Id, mint};
use commonfabric_core_verify::{MemberResult, StoredRow, Translation};
use std::{cell::RefCell, rc::Rc};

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
        *membership = join(labels, membership, &item.label)?;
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
pub struct FailedRead {
    pub refusal: Refusal,
    /// The label of what was read before, if anything was. The failure depends
    /// on it. It is an error if the label cannot be computed.
    pub label: Result<Option<TimedLabel>, Refusal>,
}

impl FailedRead {
    /// A refusal before anything is read.
    fn unread(refusal: Refusal) -> Self {
        let label = Ok(None);
        Self { refusal, label }
    }

    /// The end of a count over values. `Refused` says there that a label could
    /// not be joined, so the failure has no label either.
    fn within(refusal: Refusal, read: Result<TimedLabel, Refusal>) -> Self {
        let refused = refusal == Refusal::Refused;
        Self::after(refusal, if refused { Err(refusal) } else { read })
    }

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

    /// The same for a source that shares the reader's dictionary.
    fn beside(self, labels: &mut LabelDictionary, audience: &TimedLabel) -> Self {
        let read = self.label.and_then(|label| {
            let label = label.unwrap_or_else(|| labels.public());
            labels
                .join_ids(&label, audience)
                .map_err(|_| Refusal::Refused)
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
    let window = Window::new(args).map_err(FailedRead::unread)?;
    let items = match &*array.value {
        Value::Array(items) => items,
        Value::Reason(_) => return Ok((array.clone(), array.value.allocation_bytes())),
        _ => {
            let label = Ok(array.label.clone());
            return Err(FailedRead::after(Refusal::InvalidInput, label));
        }
    };
    let mut membership = join(labels, &array.label, &array.label).map_err(FailedRead::unread)?;
    let mut failed = None;
    let mut values = Vec::with_capacity(window.count.min(items.len()));
    for item in items {
        let included = match remaining.checked_sub(1) {
            Some(rest) => {
                *remaining = rest;
                window.include(item, &Translation::Copy, &mut membership, labels, remaining)
            }
            None => Err(Refusal::Limit),
        };
        // An item that is only taken is not read here, so a failure has the
        // label of the membership.
        match included.map_err(|refusal| FailedRead::within(refusal, Ok(membership.clone())))? {
            Ok(true) if values.len() < window.count => values.push(item.clone()),
            Ok(_) => {}
            Err(reason) => failed = failed.or(Some(reason)),
        }
    }
    sized(Datum::new(list(values, failed), membership), labels)
}

/// Gives a value with its size, unless it is too large for one value.
fn sized(value: Datum, labels: &mut LabelDictionary) -> Result<(Datum, usize), FailedRead> {
    match transfer_size(&value) {
        Ok(bytes) => Ok((value, bytes)),
        Err(refusal) => Err(FailedRead::after(refusal, read_label(&value, labels))),
    }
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

/// Where the queries of one instance are answered, or why this reader gets no answer,
/// as in [`World::member_unavailable`].
pub type QuerySources = PlanTable<Member, Result<Rc<QuerySource>, Datum>>;

/// The provider's rows, identities and policy snapshot have the lifetime
/// of this reader's projection. A new projection replaces the whole source.
pub struct QuerySource {
    plan: Rc<dyn SourcePlan>,
    world: World,
    session: Session,
    labels: Option<RefCell<LabelDictionary>>,
    audience: TimedLabel,
    direct: bool,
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

/// Whether the reader gets a new value, with fields selected from this one. Of a
/// union, the case that the value has decides.
fn selects(shape: &Translation, value: &Value) -> bool {
    match (shape, value) {
        (Translation::Union(cases), Value::Union { tag, payload }) => cases
            .get(tag)
            .is_none_or(|case| selects(case, &payload.value)),
        (Translation::Optional(ty) | Translation::OptionalColumn(ty), Value::Some(inner)) => {
            selects(ty, &inner.value)
        }
        _ => shape.selects_fields(),
    }
}

/// Adds the label of what the read of a value depended on. The value itself
/// keeps its integrity, unless it is a new one with selected fields (LABEL-116).
fn read(
    labels: &mut LabelDictionary,
    shape: &Translation,
    value: &Datum,
    observation: &TimedLabel,
) -> Result<TimedLabel, Refusal> {
    if selects(shape, &value.value) {
        join(labels, &value.label, observation)
    } else {
        cfc::observe(labels, &value.label, observation)
    }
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
        (Translation::Union(cases), Value::Union { tag, .. })
            if matches!(cases.get(tag), Some(Translation::Copy)) =>
        {
            return Ok(value.clone());
        }
        (_, Value::Reason(reason)) => Value::Reason(*reason),
        // A row wraps the value of an optional column too.
        (Translation::Optional(ty) | Translation::OptionalColumn(ty), Value::Some(v)) => {
            Value::Some(translate(v, ty, labels, remaining)?)
        }
        (Translation::OptionalColumn(ty), _) => {
            Value::Some(translate(value, ty, labels, remaining)?)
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
        // The fields of a stored row, until `Selection::keep_row` takes them.
        (
            Translation::Record(columns) | Translation::Row(StoredRow { columns, .. }),
            Value::Record(fields),
        ) => {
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
                            value.label = read(labels, &column.value, &value, &v.label)?;
                        }
                        result.insert(column.target, value);
                    }
                    None if column.optional => {
                        *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
                    }
                    None if matches!(
                        column.value,
                        Translation::Optional(_) | Translation::OptionalColumn(_)
                    ) =>
                    {
                        *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
                        let inputs = labels
                            .observed(&value.label)
                            .map_err(|_| Refusal::Refused)?;
                        result.insert(
                            column.target,
                            Datum::new(Value::Undefined, labels.computed(&inputs)),
                        );
                    }
                    None => return Err(Refusal::Missing),
                }
            }
            Value::Record(result)
        }
        _ => return Err(Refusal::InvalidInput),
    };
    let label = if !selects(shape, &value.value) && data == *value.value {
        value.label.clone()
    } else {
        let inputs = labels
            .observed(&value.label)
            .map_err(|_| Refusal::Refused)?;
        labels.computed(&inputs)
    };
    Ok(Datum::new(data, label))
}

/// The rows that one projected list can hold.
const MAX_ROWS: usize = commonfabric_core_oplib::collections::MAX_ELEMENTS;

/// The stored rows that the references in a value name, with the fields that
/// the reader of the value gets.
pub type Rows = BTreeMap<RowKey, Row>;

/// Select columns before transferring a row. Membership and ordering are
/// observations even when the selected window is empty.
pub fn result(
    shape: &MemberResult,
    output: &QueryOutput,
    floor: Option<&TimedLabel>,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<(Datum, Rows), FailedRead> {
    let mut rows = Rows::new();
    let result = window_result(shape, output, floor, labels, remaining, None, &mut rows)?;
    Ok((
        wrap(shape, result, labels).map_err(FailedRead::unread)?,
        rows,
    ))
}

/// Adds the rows of an instance that a value of its export names, as the
/// session reads them, and the rows that these name. `held` tells which rows the
/// reader of the value has itself. A row that the instance lacks, or that is more
/// than one list can hold, is left out, so that a read of it fails.
pub fn carry(
    source: &Evaluator<'_>,
    value: &Datum,
    rows: &mut Rows,
    held: impl Fn(&RowKey) -> bool,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
) -> Result<(), FailedRead> {
    let mut pending = Vec::new();
    named_rows(value, &mut pending);
    for row in rows.values() {
        for field in row.fields.values() {
            named_rows(field, &mut pending);
        }
    }
    // The rows that the value itself names come first.
    let mut next = 0;
    while let Some(key) = pending.get(next).cloned() {
        next += 1;
        if rows.len() >= MAX_ROWS {
            break;
        }
        let limit = |labels: &mut LabelDictionary| {
            FailedRead::after(Refusal::Limit, carried_label(value, next, rows, labels))
        };
        *remaining = remaining.checked_sub(1).ok_or_else(|| limit(labels))?;
        if held(&key) || rows.contains_key(&key) || source.world.omitted.contains_key(&key) {
            continue;
        }
        let Some(relation) = source.plan.relations.get(&key.relation) else {
            continue;
        };
        // The rows of one user or session stay with it.
        if relation.scope != Scope::PerSpace {
            continue;
        }
        *remaining = remaining
            .checked_sub(relation.fields.len() as u64)
            .ok_or_else(|| limit(labels))?;
        let Some(stored) = source.world.referenced(source.session, &key) else {
            continue;
        };
        let existence =
            cfc::row_membership(source.world, &key, labels).map_err(FailedRead::unread)?;
        let existence = join(labels, &existence, &stored.existence).map_err(FailedRead::unread)?;
        let mut fields = PlanTable::new();
        for (&field, definition) in &relation.fields {
            let column = FieldUse {
                relation: key.relation,
                field,
            };
            let scoped = source.plan.interface.field_scopes.contains_key(&column)
                && !source.world.scoped_fields.contains(&column);
            let value = match scoped {
                true => Err(Refusal::Refused),
                false => cfc::project_field(
                    source.world,
                    (key.relation, field),
                    &definition.ty,
                    stored.fields.get(&field),
                    labels,
                ),
            };
            // The read of such a field fails, and the others keep their values.
            let value = value.unwrap_or_else(|_| {
                Datum::new(Value::Reason(UnavailableReason::Refused), existence.clone())
            });
            named_rows(&value, &mut pending);
            fields.insert(field, value);
        }
        rows.insert(key, Row { existence, fields });
    }
    Ok(())
}

/// On exhaustion, retrace only the path through the reference that reached
/// the limit. A later reference has no say in the failure. The rows already
/// projected can themselves have supplied references.
fn carried_label(
    value: &Datum,
    mut reached: usize,
    rows: &Rows,
    labels: &mut LabelDictionary,
) -> Result<TimedLabel, Refusal> {
    let mut label = value.label.clone();
    for item in parts(value) {
        label = join(labels, &label, &item.label)?;
        if matches!(*item.value, Value::Reference(Reference::Row(_))) {
            reached -= 1;
            if reached == 0 {
                break;
            }
        }
    }
    for row in rows.values() {
        label = join(labels, &label, &row.existence)?;
        for field in row.fields.values() {
            let field = read_label(field, labels)?;
            label = join(labels, &label, &field)?;
        }
    }
    Ok(label)
}

/// Collects the stored rows that a value refers to. A reference to one field gives
/// its reader no other field, so it does not count here.
fn named_rows(value: &Datum, keys: &mut Vec<RowKey>) {
    references(value, |reference| {
        if let Reference::Row(key) = reference {
            keys.push(key.clone());
        }
    });
}

fn references(value: &Datum, mut visit: impl FnMut(&Reference)) {
    for item in parts(value) {
        if let Value::Reference(reference) = &*item.value {
            visit(reference);
        }
    }
}

/// Visits a value in the same order for both the projection and its failure label.
fn parts(value: &Datum) -> impl Iterator<Item = &Datum> {
    let mut stack = vec![value];
    std::iter::from_fn(move || {
        let item = stack.pop()?;
        stack.extend(item.children());
        Some(item)
    })
}

/// Gives the rows of another space identities of their own for one reader. An
/// identity from that space could otherwise name a row that the reader has, for
/// example if one space is a copy of the other. That holds too for a row that is
/// not among `rows`, which the reader then does not find.
/// `handle` is the reader's name for the instance that gave the value.
pub fn rename_rows(value: &mut Datum, rows: &mut Rows, handle: Id) {
    let identity = SpaceIdentity::new(handle.as_bytes());
    let name = |collection| {
        let cause = Cause::Occurrence {
            collection,
            ingress: 0,
            ordinal: 0,
        };
        mint(&identity, &cause)
    };
    rename_in(value, &name);
    *rows = std::mem::take(rows)
        .into_iter()
        .map(|(mut key, mut row)| {
            key.id = name(key.id);
            for field in row.fields.values_mut() {
                rename_in(field, &name);
            }
            (key, row)
        })
        .collect();
}

/// Lets a reader read the rows that a value names. The reader cannot change them
/// through the value. A row that the reader has itself stays as it is, so a
/// reference to it is one to change it with.
pub fn receive(
    world: &mut World,
    session: &Session,
    provider: Id,
    rows: Rows,
    labels: &mut LabelDictionary,
) -> Result<(), Refusal> {
    let Some(reader) = session.reader() else {
        return Ok(());
    };
    for (key, mut row) in rows {
        if world.rows.contains_key(&key) || world.omitted.contains_key(&key) {
            continue;
        }
        // Two exports can give different fields of one row.
        if let Some(known) = world.references.get(&key).and_then(|r| r.get(session).ok()) {
            row.existence = join(labels, &row.existence, &known.existence)?;
            for (field, value) in &known.fields {
                if !row.fields.contains_key(field) {
                    row.fields.insert(*field, value.clone());
                }
            }
        }
        let mut read = crate::runtime::ReferenceRead::new(reader.clone(), Ok(row));
        read.provider = Some(provider);
        world.references.insert(key, read);
    }
    Ok(())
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
    wrap(shape, value, labels)
}

fn wrap(
    shape: &MemberResult,
    value: Datum,
    labels: &mut LabelDictionary,
) -> Result<Datum, Refusal> {
    if !shape.wrap || matches!(*value.value, Value::Reason(_)) {
        return Ok(value);
    }
    let label = join(labels, &value.label, &value.label)?;
    Ok(Datum::new(Value::Some(value), label))
}

/// Makes a value from the rows of a query. A failure has the label of what
/// was used up to then.
fn window_result(
    shape: &MemberResult,
    output: &QueryOutput,
    floor: Option<&TimedLabel>,
    labels: &mut LabelDictionary,
    remaining: &mut u64,
    window: Option<&Window<'_>>,
    rows: &mut Rows,
) -> Result<Datum, FailedRead> {
    let count = window.map_or(MAX_ROWS, |w| w.count).min(output.rows.len());
    let mut selection = Selection {
        membership: output.existence.clone(),
        values: Vec::with_capacity(count),
        failed: None,
        rows,
    };
    let result = selection
        .fill(shape, output, labels, remaining, window)
        .and_then(|()| selection.finish(shape, window.is_some(), floor, labels));
    result.map_err(|refusal| {
        let label = join_nested_labels(selection.membership, &selection.values, labels);
        let label = label.map_err(|_| Refusal::Refused);
        let label = label.and_then(|label| match floor {
            Some(floor) => join(labels, &label, floor),
            None => Ok(label),
        });
        FailedRead::within(refusal, label)
    })
}

/// The values made from the rows of a query so far.
struct Selection<'a> {
    /// The label of the rows, and of the values that a predicate compared.
    membership: TimedLabel,
    values: Vec<Datum>,
    failed: Option<UnavailableReason>,
    /// The stored rows that the values refer to.
    rows: &'a mut Rows,
}

impl Selection<'_> {
    fn observe(&mut self, label: &TimedLabel, labels: &mut LabelDictionary) -> Result<(), Refusal> {
        self.membership = join(labels, &self.membership, label)?;
        Ok(())
    }

    fn finish(
        &mut self,
        shape: &MemberResult,
        windowed: bool,
        floor: Option<&TimedLabel>,
        labels: &mut LabelDictionary,
    ) -> Result<Datum, Refusal> {
        let element = match &shape.value {
            // A window of one array has its items as the values.
            Translation::Array(element) if windowed && !shape.sequence => &**element,
            shape => shape,
        };
        // The caller reads the whole list, so each value has the label of all rows.
        for value in &mut self.values {
            value.label = read(labels, element, value, &self.membership)?;
            if let Some(floor) = floor {
                value.label = match selects(element, &value.value) {
                    true => join(labels, &value.label, floor)?,
                    false => cfc::declare(labels, &value.label, floor)?,
                };
            }
        }
        if shape.sequence || windowed {
            if let Some(floor) = floor {
                self.observe(floor, labels)?;
            }
            let values = std::mem::take(&mut self.values);
            return Ok(Datum::new(
                list(values, self.failed),
                self.membership.clone(),
            ));
        }
        match self.values.as_slice() {
            [value] => Ok(value.clone()),
            _ => Err(Refusal::InvalidInput),
        }
    }

    fn fill(
        &mut self,
        shape: &MemberResult,
        output: &QueryOutput,
        labels: &mut LabelDictionary,
        remaining: &mut u64,
        window: Option<&Window<'_>>,
    ) -> Result<(), Refusal> {
        for (index, row) in output.rows.iter().enumerate() {
            self.observe(&row.record.label, labels)?;
            if window.is_none() && index == MAX_ROWS {
                return Err(Refusal::Limit);
            }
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
                        let by = labels
                            .observed(&row.record.label)
                            .map_err(|_| Refusal::Refused)?;
                        missing = Datum::new(Value::Undefined, labels.computed(&by));
                        &missing
                    }
                    Err(error) => return Err(error),
                },
                None => &row.record,
            };
            if let Value::Reason(reason) = *source.value
                && (shape.sequence || window.is_some())
            {
                self.observe(&source.label, labels)?;
                self.failed = self.failed.or(Some(reason));
                continue;
            }
            if let Some(w) = window {
                if !shape.sequence {
                    self.observe(&source.label, labels)?;
                    let (Value::Array(items), [_]) = (&*source.value, output.rows.as_slice())
                    else {
                        // A second row decides this without its contents.
                        if let Some(second) = output.rows.get(1) {
                            self.observe(&second.record.label, labels)?;
                        }
                        return Err(Refusal::InvalidInput);
                    };
                    let element = match &shape.value {
                        Translation::Array(element) => &**element,
                        Translation::Copy => &Translation::Copy,
                        _ => return Err(Refusal::InvalidInput),
                    };
                    for item in items {
                        *remaining = remaining.checked_sub(1).ok_or(Refusal::Limit)?;
                        if self.includes(w, item, element, labels, remaining)? {
                            let value = self.translate(item, element, labels, remaining)?;
                            self.values.push(value);
                        }
                    }
                    break;
                }
                if !self.includes(w, source, &shape.value, labels, remaining)? {
                    continue;
                }
            }
            let mut value = self.translate(source, &shape.value, labels, remaining)?;
            value.label = read(labels, &shape.value, &value, &row.record.label)?;
            if let Translation::Row(stored) = &shape.value
                && !matches!(*value.value, Value::Reason(_))
            {
                value = self.keep_row(value, stored, row.id)?;
            }
            if shape.sequence {
                value.set_occurrence(row.id, self.values.len() as u64);
            }
            self.values.push(value);
        }
        Ok(())
    }

    /// Keeps the fields of a stored row, and gives a reference to the row. The
    /// reference has the label of the record, and so does the row's existence.
    fn keep_row(&mut self, value: Datum, stored: &StoredRow, id: Id) -> Result<Datum, Refusal> {
        let Value::Record(fields) = &*value.value else {
            return Err(Refusal::InvalidInput);
        };
        let key = RowKey {
            relation: stored.relation,
            id,
        };
        let fields = fields
            .iter()
            .map(|(&field, value)| (FieldId(field), value.clone()))
            .collect();
        let existence = value.label.clone();
        self.rows.insert(key.clone(), Row { existence, fields });
        Ok(Datum::new(
            Value::Reference(Reference::Row(key)),
            value.label,
        ))
    }

    /// Reports whether the window takes this item.
    fn includes(
        &mut self,
        window: &Window<'_>,
        item: &Datum,
        shape: &Translation,
        labels: &mut LabelDictionary,
        remaining: &mut u64,
    ) -> Result<bool, Refusal> {
        match window.include(item, shape, &mut self.membership, labels, remaining)? {
            Ok(matches) => Ok(matches && self.values.len() < window.count),
            Err(reason) => {
                self.failed = self.failed.or(Some(reason));
                Ok(false)
            }
        }
    }

    /// Translates one item. If that fails, the item itself is among the values
    /// whose labels the failure has.
    fn translate(
        &mut self,
        item: &Datum,
        shape: &Translation,
        labels: &mut LabelDictionary,
        remaining: &mut u64,
    ) -> Result<Datum, Refusal> {
        translate(item, shape, labels, remaining).inspect_err(|_| self.values.push(item.clone()))
    }
}

/// Whether a value refers to a stored row, or to a field of one.
fn names_row(value: &Datum) -> bool {
    let mut stack = vec![value];
    while let Some(item) = stack.pop() {
        if let Value::Reference(Reference::Row(_) | Reference::Field { .. }) = &*item.value {
            return true;
        }
        stack.extend(item.value.children());
    }
    false
}

/// Gives new names to the rows that a value of another server refers to. That server
/// chooses the identities, and one of them could be that of a row of the reader. An
/// identity does not say its space yet (DATA-16), so each counts as a row of `space`,
/// the space of the instance that gave the value. Its instances give a row the same
/// name. The name is no secret, because `space` is known.
pub fn rename(value: &mut Datum, space: &[u8; 32]) {
    let identity = SpaceIdentity::new(space);
    rename_in(value, &|id| {
        let cause = Cause::Derived {
            site: SiteId(*b"commonfabric/another-space/row/1"),
            from: Derivation::Input(id),
        };
        mint(&identity, &cause)
    });
}

/// Renames references without copying the contents of values that name no row.
fn rename_in(value: &mut Datum, name: &impl Fn(Id) -> Id) {
    if !names_row(value) {
        return;
    }
    crate::instances::rename_references(value, &|reference| {
        if let Reference::Row(key) | Reference::Field { row: key, .. } = reference {
            key.id = name(key.id);
        }
    });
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

/// The result of a query that another instance ran.
pub(crate) struct Answer {
    pub value: Datum,
    pub bytes: usize,
    /// Whether the value comes from another space, and its label is only that
    /// of the space.
    pub plain: bool,
}

impl QuerySource {
    /// `audience` is the label of whatever the source answers. `direct` says
    /// that it tells only who may read the source, and not also which instance
    /// a private input names.
    pub fn new(
        plan: Rc<dyn SourcePlan>,
        world: World,
        session: Session,
        labels: Option<LabelDictionary>,
        audience: TimedLabel,
        direct: bool,
    ) -> Self {
        Self {
            plan,
            world,
            session,
            labels: labels.map(RefCell::new),
            audience,
            direct,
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
    ) -> Result<Answer, FailedRead> {
        if reader.session.principal_key() != self.session.principal_key()
            || args
                .iter()
                .any(|a| cfc::readable(a, reader.session.clearance(), labels) != Ok(true))
        {
            return Err(FailedRead::unread(Refusal::Refused));
        }
        let plan = self.plan.plan();
        let (shape, argument, window) = match member {
            Member::Method(id) => {
                let query = &contract.queries[&id];
                let binding = reader
                    .plan
                    .member_query(query, &plan)
                    .ok_or(FailedRead::unread(Refusal::InvalidInput))?;
                if query.parameters.len() != 1 {
                    return Err(FailedRead::unread(Refusal::InvalidInput));
                }
                let argument = translate(&args[0], &binding.argument, labels, remaining)
                    .map_err(FailedRead::unread)?;
                (binding.result, Some(argument), None)
            }
            Member::Window(id) => {
                let shape = reader
                    .plan
                    .array_result(&contract.outputs[&id], &plan)
                    .ok_or(FailedRead::unread(Refusal::InvalidInput))?;
                let window = Window::new(args).map_err(FailedRead::unread)?;
                (shape, None, Some(window))
            }
        };
        let view = &plan.views[&shape.view];
        let floor = match view.label {
            LabelExpr::Declared { policy } => {
                let floor = self.world.policies.get(&policy);
                Some(floor.ok_or(FailedRead::unread(Refusal::Refused))?)
            }
            _ => None,
        };
        let mut evaluate = |argument: Option<Datum>, dictionary: &mut LabelDictionary| {
            let mut counters = EvalCounters::default();
            // A reader that goes on past a failed value reads the reasons
            // here too.
            let result = Evaluator {
                isolated: reader.isolated,
                unread_as_pending: reader.unread_as_pending,
                needed_unread: reader.needed_unread,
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
            let output = match result {
                Ok(output) => output,
                Err(refusal) => {
                    let observed = counters.query_fault_label.clone();
                    let failed = counters
                        .take_failure_or_bound()
                        .filter(|_| reader.isolated && refusal != Refusal::Limit);
                    // A query without a label failed to join one.
                    let label = failed.as_ref().map(|value| value.label.clone());
                    let label = label.or(observed).ok_or(Refusal::Refused);
                    let label = label.and_then(|label| match floor {
                        Some(floor) => join(dictionary, &label, floor),
                        None => Ok(label),
                    });
                    return match (failed, label) {
                        (Some(mut value), Ok(label)) => {
                            value.label = label;
                            Ok((value, 0))
                        }
                        (_, label) => Err(FailedRead::after(refusal, label)),
                    };
                }
            };
            let answer = window_result(
                &shape,
                &output,
                floor,
                dictionary,
                remaining,
                window.as_ref(),
                &mut Rows::new(),
            )?;
            sized(answer, dictionary)
        };
        let (value, bytes, plain) = if let Some(source) = &self.labels {
            let mut dictionary = source
                .try_borrow_mut()
                .map_err(|_| FailedRead::unread(Refusal::Limit))?;
            let arg = argument
                .as_ref()
                .map(|value| crate::across::transfer(value, labels, &mut dictionary))
                .transpose()
                .map_err(FailedRead::unread)?;
            evaluate(arg, &mut dictionary)
                .and_then(|(value, bytes)| {
                    let plain = self.direct && crate::across::unrestricted(&value, &dictionary);
                    transfer_observing(&value, &dictionary, labels, &self.audience)
                        .map(|value| (value, bytes, plain))
                        .map_err(|refusal| {
                            FailedRead::after(refusal, read_label(&value, &mut dictionary))
                        })
                })
                .map_err(|failed| failed.across(&dictionary, labels, &self.audience))?
        } else {
            let (mut value, bytes) = evaluate(argument, labels)
                .map_err(|failed| failed.beside(labels, &self.audience))?;
            value.label = cfc::observe(labels, &value.label, &self.audience)
                .map_err(|_| FailedRead::after(Refusal::Refused, Err(Refusal::Refused)))?;
            (value, bytes, false)
        };
        if cfc::readable(&value, reader.session.clearance(), labels) != Ok(true) {
            let label = read_label(&value, labels);
            return Err(FailedRead::after(Refusal::Refused, label));
        }
        Ok(Answer {
            value,
            bytes,
            plain,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use commonfabric_core_compiler::{
        CompileRequest, CompileResponse, LockMode, compile_in_process,
    };
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::{Atom, Clearance, Label, MemoPosition, make_principal};
    use commonfabric_core_oplib::collections::MAX_VALUE_BYTES;
    use commonfabric_core_verify::MemberColumn;

    #[test]
    fn a_failed_read_has_the_audience_of_its_source() {
        let mut labels = LabelDictionary::new();
        let audience = labels
            .intern(Label {
                confidentiality: vec![vec![Atom::User("reader".into())]],
                integrity: vec![],
            })
            .unwrap();
        let public = labels.public();
        for failed in [
            FailedRead::unread(Refusal::Limit),
            FailedRead::after(Refusal::Limit, Ok(public)),
        ] {
            let failed = failed.beside(&mut labels, &audience);
            assert_eq!(failed.refusal, Refusal::Limit);
            assert_eq!(failed.label, Ok(Some(audience.clone())));
        }
        let unknown = FailedRead::after(Refusal::Refused, Err(Refusal::Refused));
        let unknown = unknown.beside(&mut labels, &audience);
        assert_eq!(unknown.label, Err(Refusal::Refused));
    }

    /// The new identity depends on the row and on its space.
    #[test]
    fn a_row_that_another_server_names_gets_an_identity_of_its_own() {
        let public = LabelDictionary::new().public();
        let datum = |value| Datum::new(value, public.clone());
        let key = |n: u8| crate::RowKey {
            relation: RelationId(1),
            id: Id::from_bytes([n; 32]),
        };
        let row = |n| datum(Value::Reference(Reference::Row(key(n))));
        let field = datum(Value::Reference(Reference::Field {
            row: key(1),
            field: FieldId(0),
            writable: true,
        }));
        let record = datum(Value::Record([(0, row(1))].into_iter().collect()));
        let value = datum(Value::Array(vec![
            row(1),
            row(2),
            field,
            datum(Value::Some(row(1))),
            record,
            datum(Value::Object(vec![("line".into(), row(1))])),
            datum(Value::Set(vec![row(1)])),
            datum(Value::Map(vec![(row(1), row(2))])),
            datum(Value::Union {
                tag: 0,
                payload: row(1),
            }),
            datum(Value::Reference(Reference::Pattern {
                use_id: SubPlanUseId(0),
                bindings: [(InputId(0), row(1))].into_iter().collect(),
            })),
        ]));
        let named = |route: &[u8]| {
            let mut value = value.clone();
            for &space in route {
                rename(&mut value, &[space; 32]);
            }
            let (mut keys, mut stack) = (vec![], vec![&value]);
            while let Some(item) = stack.pop() {
                if let Value::Reference(Reference::Row(key) | Reference::Field { row: key, .. }) =
                    &*item.value
                {
                    assert_eq!(key.relation, RelationId(1));
                    keys.push(key.id);
                }
                stack.extend(item.value.children());
            }
            keys.sort();
            keys.dedup();
            assert_eq!(keys.len(), 2, "{keys:?}");
            keys
        };
        assert_eq!(named(&[8]), named(&[8]));
        // A row passed to another server and back stays a foreign row.
        let mut all = [named(&[]), named(&[8]), named(&[9]), named(&[8, 9])].concat();
        all.sort();
        all.dedup();
        assert_eq!(all.len(), 8, "{all:?}");
    }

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
                result(&shape, &output, None, &mut labels, &mut 0)
                    .map(|(value, _)| value)
                    .map_err(|e| e.refusal),
                Err(Refusal::Limit)
            ));
            let (projected, _) = result(&shape, &output, None, &mut labels, &mut 10).unwrap();
            if present {
                assert!(
                    matches!(&*projected.value,Value::Some(v) if matches!(&*v.value,Value::Array(a) if a.is_empty()))
                );
            } else {
                assert!(matches!(&*projected.value, Value::Undefined));
            }
        }
    }

    // The provider chose the rows, and the reader reads all of them. Both
    // restrict who may read a value, and neither changes what is known about it.
    // A record with some of the fields is another value.
    #[test]
    fn a_value_of_another_instance_keeps_its_integrity_when_it_is_read_whole() {
        use commonfabric_core_kernel::{IntegrityAtom, Label};
        let mut labels = LabelDictionary::new();
        let author = IntegrityAtom::AuthoredBy {
            sender: "ada".into(),
            message_id: None,
        };
        let represents = IntegrityAtom::RepresentsPrincipal {
            subject: "ada".into(),
        };
        let evidence = Label {
            confidentiality: vec![],
            integrity: vec![author, represents],
        };
        let evidence = labels.intern(evidence).unwrap();
        let integrity = labels.resolve(&evidence).unwrap().integrity().to_vec();
        let [chosen, listed, declared] = ["chosen", "listed", "declared"].map(|reader| {
            let label = Label {
                confidentiality: vec![vec![Atom::User(reader.into())]],
                integrity: vec![],
            };
            labels.intern(label).unwrap()
        });
        let row = |n: u8, tag: Option<u32>| {
            let name = Datum::new(Value::Text("Ada".into()), evidence.clone());
            let person = Value::Record([(0, name.clone()), (1, name)].into());
            let mut person = Datum::new(person, evidence.clone());
            if let Some(tag) = tag {
                let payload = person;
                person = Datum::new(Value::Union { tag, payload }, evidence.clone());
            }
            OutputRow {
                id: Id::from_bytes([n; 32]),
                record: Datum::new(Value::Record([(7, person)].into()), chosen.clone()),
                order: Rc::new(crate::runtime::QueryOrder::Ordinal(n.into())),
            }
        };
        let whole = Translation::Copy;
        let selected = Translation::Record(vec![MemberColumn {
            source: 0,
            target: 0,
            optional: false,
            value: Translation::Copy,
        }]);
        // The reader names every field of the first case and one of the second.
        let either = Translation::Union([(0, whole.clone()), (1, selected.clone())].into());
        for (sequence, wrap, value, tag, kept) in [
            (true, false, &whole, None, true),
            (false, false, &whole, None, true),
            (false, true, &whole, None, true),
            (true, false, &selected, None, false),
            (false, false, &selected, None, false),
            (true, false, &either, Some(0), true),
            (false, false, &either, Some(0), true),
            (true, false, &either, Some(1), false),
            (false, false, &either, Some(1), false),
        ] {
            let shape = MemberResult {
                view: ViewId(0),
                sequence,
                wrap,
                column: Some(FieldId(7)),
                value: value.clone(),
            };
            let output = QueryOutput {
                rows: (0..if sequence { 2 } else { 1 })
                    .map(|n| row(n, tag))
                    .collect(),
                existence: listed.clone(),
                cursors: Default::default(),
            };
            let floor = Some(&declared);
            let (result, _) = result(&shape, &output, floor, &mut labels, &mut 20).unwrap();
            let people = match &*result.value {
                Value::Array(items) => items.clone(),
                Value::Some(person) => vec![person.clone()],
                _ => vec![result],
            };
            assert_eq!(people.len(), output.rows.len());
            for person in people {
                let label = labels.resolve(&person.label).unwrap();
                assert_eq!(label.integrity(), if kept { &*integrity } else { &[] });
                assert_eq!(label.confidentiality().len(), 3, "{label:?}");
                let person = match &*person.value {
                    Value::Union { payload, .. } => payload,
                    _ => &person,
                };
                let Value::Record(fields) = &*person.value else {
                    panic!("expected a record")
                };
                assert_eq!(fields[&0].label, evidence);
            }
        }
    }

    // An optional field is absent, holds `Undefined` or holds its value. An
    // optional column of a row can hold `Some`. The label of each part survives
    // the selection.
    #[test]
    fn a_selected_record_keeps_absent_fields_and_the_label_of_each_value() {
        use commonfabric_core_kernel::{IntegrityAtom, Label};
        let mut labels = LabelDictionary::new();
        let mut label = |reader: &str| {
            let represents = IntegrityAtom::RepresentsPrincipal {
                subject: reader.into(),
            };
            let author = IntegrityAtom::AuthoredBy {
                sender: reader.into(),
                message_id: None,
            };
            let integrity = vec![represents, author];
            let confidentiality = vec![vec![Atom::User(reader.into())]];
            labels
                .intern(Label {
                    confidentiality,
                    integrity,
                })
                .unwrap()
        };
        let [whole, presence, inner, load, dropped] =
            ["whole", "presence", "inner", "load", "dropped"].map(&mut label);
        let bare_whole = labels.join_ids(&whole, &whole).unwrap();
        let bare_joined = labels.join_ids(&inner, &presence).unwrap();
        let bare_inner = labels.join_ids(&inner, &inner).unwrap();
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
        let int = |n, label: &TimedLabel| Datum::new(Value::Int(n), label.clone());
        let held = |label| record(vec![(0, int(9, &dropped)), (1, int(7, &load))], label);
        let selected = |label| record(vec![(0, int(7, &load))], label);
        let absent = Datum::new(Value::Undefined, presence.clone());
        let computed = Datum::new(Value::Some(held(&inner)), presence.clone());
        for (given, read) in [
            (None, None),
            (Some(absent.clone()), Some(absent)),
            (Some(held(&inner)), Some(selected(&bare_inner))),
            (Some(computed), Some(selected(&bare_joined))),
        ] {
            let field = given.map(|v| (3, v)).into_iter();
            let given = record(field.chain([(4, int(5, &dropped))]).collect(), &whole);
            let expected = read.map(|v| (0, v)).into_iter().collect();
            let result = translate(&given, &shape, &mut labels, &mut 20).unwrap();
            assert_eq!(result, record(expected, &bare_whole));
        }

        // A reader that allows `undefined` gets the field in each case, with one
        // wrapper around a value.
        let shape = Translation::OptionalColumn(Box::new(Translation::Copy));
        let shape = Translation::Record(vec![column(3, 0, false, shape)]);
        let some = |label| Datum::new(Value::Some(int(7, &inner)), label);
        let absent = |label| Datum::new(Value::Undefined, label);
        for (given, read) in [
            (None, absent(bare_whole.clone())),
            (Some(absent(presence.clone())), absent(presence.clone())),
            (Some(int(7, &inner)), some(bare_inner)),
            (Some(some(presence.clone())), some(presence)),
        ] {
            let given = record(given.map(|v| (3, v)).into_iter().collect(), &whole);
            let result = translate(&given, &shape, &mut labels, &mut 20).unwrap();
            assert_eq!(result, record(vec![(0, read)], &bare_whole));
        }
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
    fn a_failed_window_has_the_label_of_what_it_read() {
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
            // The length of the list decides this.
            (3, 4, 2, Some(Some(&public))),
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
        let absent = Datum::new(Value::Undefined, private.clone());
        let count = [Datum::new(Value::Int(1), public)];
        let failed = window(&absent, &count, &mut labels, &mut 3).unwrap_err();
        assert_eq!(failed.label, Ok(Some(private)));
    }

    /// Each row has a public key, a value of its own reader and a value of
    /// bob.
    #[test]
    fn a_failed_answer_has_the_label_of_what_was_read_for_it() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let [alice, bob, carol] = ["alice", "bob", "carol"].map(|name| {
            let label = commonfabric_core_kernel::Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                integrity: vec![],
            };
            labels.intern(label).unwrap()
        });
        let text = |label: &TimedLabel| Datum::new(Value::Text("a".into()), label.clone());
        let rows = [&alice, &carol].map(|own| {
            let fields = [(0, text(&public)), (1, text(own)), (2, text(&bob))];
            OutputRow {
                id: Id::from_bytes([1; 32]),
                record: Datum::new(Value::Record(fields.into()), public.clone()),
                order: Rc::new(crate::runtime::QueryOrder::Ordinal(0)),
            }
        });
        let output = QueryOutput {
            rows: rows.into(),
            existence: public.clone(),
            cursors: Default::default(),
        };
        let column = |source| MemberColumn {
            source,
            target: source,
            value: Translation::Copy,
            optional: false,
        };
        let own = MemberResult {
            view: ViewId(0),
            column: None,
            value: Translation::Record(vec![column(0), column(1)]),
            sequence: true,
            wrap: false,
        };
        let one = MemberResult {
            column: Some(FieldId(1)),
            value: Translation::Record(vec![]),
            ..own.clone()
        };
        let window = Window {
            count: 1,
            filter: Some((0, &Text::from("a"))),
        };
        let both = labels.join_ids(&alice, &carol).unwrap();
        let with_bob = labels.join_ids(&alice, &bob).unwrap();
        // The first row takes 4 units of fuel, or 9 with the predicate, whose
        // comparison starts after 3 units and takes 3.
        for (shape, window, fuel, expected) in [
            // A column that the reader does not name is not part of a finished row.
            (&own, None, 4, &alice),
            // The second row is compared and not read, because one is enough.
            (&own, Some(&window), 14, &alice),
            // A row that is not finished can have been read as a whole.
            (&own, None, 3, &with_bob),
            // A text is no record.
            (&one, None, 100, &alice),
            (&own, None, 0, &public),
        ] {
            let failed = window_result(
                shape,
                &output,
                None,
                &mut labels,
                &mut { fuel },
                window,
                &mut Rows::new(),
            )
            .err();
            let label = failed.map(|failed| failed.label.unwrap().unwrap());
            assert_eq!(label.as_ref(), Some(expected), "{fuel}");
        }
        let answer = window_result(
            &own,
            &output,
            None,
            &mut labels,
            &mut 8,
            None,
            &mut Rows::new(),
        )
        .unwrap();
        assert_eq!(read_label(&answer, &mut labels), Ok(both));
    }

    /// What decides the end of a count is in its label: each row that it
    /// reached, a compared key, a failed value, a stored list and the floor.
    #[test]
    fn a_failed_answer_has_the_label_of_its_rows_keys_and_floor() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let [alice, bob, carol] = ["alice", "bob", "carol"].map(|name| {
            let label = commonfabric_core_kernel::Label {
                confidentiality: vec![vec![Atom::User(name.into())]],
                integrity: vec![],
            };
            labels.intern(label).unwrap()
        });
        let row = |label: &TimedLabel, field: Datum| OutputRow {
            id: Id::from_bytes([1; 32]),
            record: Datum::new(Value::Record([(0, field)].into()), label.clone()),
            order: Rc::new(crate::runtime::QueryOrder::Ordinal(0)),
        };
        let text = |label: &TimedLabel| Datum::new(Value::Text("a".into()), label.clone());
        let stored =
            |label: &TimedLabel| Datum::new(Value::Array(vec![text(&public); 3]), label.clone());
        let failed = Datum::new(Value::Reason(UnavailableReason::Error), carol.clone());
        let list = MemberResult {
            view: ViewId(0),
            column: Some(FieldId(0)),
            value: Translation::Copy,
            sequence: true,
            wrap: false,
        };
        let records = MemberResult {
            column: None,
            ..list.clone()
        };
        let one = MemberResult {
            sequence: false,
            ..list.clone()
        };
        let all = Window {
            count: 9,
            filter: None,
        };
        let keyed = Window {
            count: 9,
            filter: Some((0, &Text::from("a"))),
        };
        let both = labels.join_ids(&alice, &carol).unwrap();
        let mut many = vec![row(&alice, text(&public)); MAX_ROWS];
        many.push(row(&carol, text(&public)));
        for (shape, rows, floor, window, fuel, expected) in [
            // The first row above the limit decides this, so it counts too.
            (&list, many.clone(), None, None, 1 << 20, &both),
            // Without fuel for the rows before it, that row is not reached.
            (&list, many, None, None, 9, &alice),
            (
                &list,
                vec![row(&alice, text(&public))],
                None,
                None,
                0,
                &alice,
            ),
            (
                &list,
                vec![row(&public, text(&public))],
                Some(&bob),
                None,
                0,
                &bob,
            ),
            (
                &records,
                vec![row(&public, text(&carol))],
                None,
                Some(&keyed),
                1,
                &carol,
            ),
            (
                &list,
                vec![row(&public, failed), row(&public, text(&public))],
                None,
                None,
                1,
                &carol,
            ),
            (
                &one,
                vec![row(&public, stored(&carol))],
                None,
                Some(&all),
                2,
                &carol,
            ),
            (
                &one,
                vec![row(&public, text(&carol))],
                None,
                Some(&all),
                9,
                &carol,
            ),
            (
                &one,
                vec![row(&alice, text(&public)), row(&carol, text(&public))],
                None,
                None,
                9,
                &both,
            ),
            (
                &one,
                vec![row(&alice, stored(&public)), row(&carol, stored(&public))],
                None,
                Some(&all),
                9,
                &both,
            ),
        ] {
            let output = QueryOutput {
                rows,
                existence: public.clone(),
                cursors: Default::default(),
            };
            let result = window_result(
                shape,
                &output,
                floor,
                &mut labels,
                &mut { fuel },
                window,
                &mut Rows::new(),
            );
            let label = result.map_err(|failed| failed.label.unwrap().unwrap());
            assert_eq!(label.as_ref().unwrap_err(), expected, "{fuel}");
        }
    }

    fn verified(source: &str) -> Rc<commonfabric_core_verify::InstalledPlan> {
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
    }

    /// Another instance says that it needed the result of a call that the reader
    /// may not read. When the reader asks again, that call reads as pending.
    #[test]
    fn a_query_of_another_instance_reads_a_withheld_call_as_its_reader_does() {
        let provider = verified(
            r#"import {handler, once, pattern, type PatternState} from "@commonfabric/pattern-language";
type State = {title: string};
const keep = handler<{note: string}, State>(({note}, s) => { s.title = note; });
export const Page = pattern((s: PatternState<State>) => {
  const kept = keep(s);
  return {kept, detail: (q: {text: string}) => ({text: once(kept, {note: "x"}).pending ? q.text : "kept"})};
});"#,
        );
        let reader = verified(
            r#"import {pattern, type InstanceRef, type PatternState} from "@commonfabric/pattern-language";
type Card = {detail: (q: {text: string}) => {text: string}};
export const Page = pattern((s: PatternState<{card: InstanceRef<Card>}>) => ({
  shown: s.card.detail({text: "waiting"}).text,
}));"#,
        );
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let [clearance, private] = ["reader", "other"].map(|name| Atom::User(name.into()));
        let clearance = Clearance::new(
            &make_principal(0, &[clearance]),
            &[],
            MemoPosition::default(),
            None,
        );
        let private = Label {
            confidentiality: vec![vec![private]],
            integrity: vec![],
        };
        let private = labels.intern(private).unwrap();
        let session = Session::authenticated(
            "reader".into(),
            public.clone(),
            clearance,
            vec![1],
            vec![],
            0,
        );
        let finished = Datum::new(Value::Bool(false), public.clone());
        let output = Datum::new(Value::Record([(1, finished)].into()), private);
        let rule = *provider.verified().rules.keys().next().unwrap();
        let state = RowKey {
            relation: RelationId(rule.0),
            id: crate::issues::held(rule, Id::from_bytes([0; 32])),
        };
        let mut world = World::default();
        let row = crate::Row {
            existence: public.clone(),
            fields: [(FieldId(11), output)].into(),
        };
        world.rows.insert(state, row);
        let source = QuerySource::new(provider, world, session.clone(), None, public.clone(), true);
        let identity = SpaceIdentity::new(&[7; 32]);
        let reader = reader.verified();
        let contract = reader.interface.requires.values().next().unwrap();
        let method = *contract.queries.keys().next().unwrap();
        let world = World::default();
        let (bindings, authority) = Default::default();
        let text = Datum::new(Value::Text("waiting".into()), public.clone());
        let args = [Datum::new(
            Value::Record([(0, text)].into()),
            public.clone(),
        )];
        for unread_as_pending in [false, true] {
            let needed = std::cell::Cell::new(false);
            let evaluator = Evaluator {
                isolated: true,
                unread_as_pending,
                needed_unread: Some(&needed),
                ..Evaluator::new(&reader, &world, &session, &identity, &bindings, &authority)
            };
            let member = Member::Method(method);
            let answer = source.call(
                &evaluator,
                contract,
                member,
                &args,
                &mut labels,
                &mut 1_000_000,
            );
            let answer = answer.ok().unwrap().value;
            let waiting = Value::Text("waiting".into());
            let shown = matches!(&*answer.value, Value::Record(fields)
                if fields.get(&0).is_some_and(|text| *text.value == waiting));
            assert_eq!(shown, unread_as_pending);
            assert_eq!(needed.get(), !unread_as_pending);
        }
    }

    #[test]
    fn a_reader_pays_for_a_query_of_another_instance_that_fails() {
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
                None,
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
            true,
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
                Ok(Answer { value, .. }) => value.reason().map(|_| value.label),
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
                None,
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
                &mut Rows::new(),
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
    fn a_single_unavailable_row_keeps_its_reason() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let reason = Value::Reason(UnavailableReason::Syncing);
        let output = QueryOutput {
            existence: public.clone(),
            rows: vec![OutputRow {
                id: Id::from_bytes([1; 32]),
                record: Datum::new(reason.clone(), public),
                order: Rc::new(crate::runtime::QueryOrder::Ordinal(0)),
            }],
            cursors: Default::default(),
        };
        let shape = MemberResult {
            view: ViewId(0),
            column: None,
            value: Translation::Row(StoredRow {
                relation: RelationId(1),
                columns: vec![],
            }),
            sequence: false,
            wrap: false,
        };
        let (value, rows) = result(&shape, &output, None, &mut labels, &mut 100).unwrap();
        assert_eq!(*value.value, reason);
        assert!(rows.is_empty());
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
        let (list, _) = result(&shape, &output, None, &mut labels, &mut 100).unwrap();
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
            let list = window_result(
                shape,
                output,
                None,
                &mut labels,
                &mut 100,
                Some(&window),
                &mut Rows::new(),
            )
            .unwrap();
            let Value::Array(values) = &*list.value else {
                panic!("{list:?}");
            };
            let found: Vec<_> = values.iter().map(|value| &value.label).collect();
            assert_eq!((&list.label, found), (&own, vec![&own]));
        }
    }

    /// Rows of another space get names of their own, also where one row names
    /// another. The reader keeps a row that it has itself.
    #[test]
    fn received_rows_do_not_replace_those_of_the_reader() {
        let mut labels = LabelDictionary::new();
        let public = labels.public();
        let key = |n: u8| RowKey {
            relation: RelationId(1),
            id: Id::from_bytes([n; 32]),
        };
        let link = |key: RowKey| Datum::new(Value::Reference(Reference::Row(key)), public.clone());
        let row = |value: Datum| Row {
            existence: public.clone(),
            fields: [(FieldId(0), value)].into(),
        };
        let text = |text: &str| Datum::new(Value::Text(text.into()), public.clone());
        let rows = Rows::from([(key(1), row(link(key(2)))), (key(2), row(text("given")))]);

        let handles = [Id::from_bytes([8; 32]), Id::from_bytes([9; 32])];
        let [first, second] = handles.map(|handle| {
            let mut value = Datum::new(Value::Array(vec![link(key(1))]), public.clone());
            let mut rows = rows.clone();
            rename_rows(&mut value, &mut rows, handle);
            let mut named = Vec::new();
            named_rows(&value, &mut named);
            let [name] = named.as_slice() else {
                panic!("{named:?}")
            };
            named_rows(&rows[name].fields[&FieldId(0)], &mut named);
            assert_eq!(rows[&named[1]], row(text("given")));
            assert!(!rows.contains_key(&key(1)) && !rows.contains_key(&key(2)));

            // A row that did not come with the value could be one of the reader's.
            let place = Reference::Field {
                row: key(3),
                field: FieldId(0),
                writable: true,
            };
            let place = Datum::new(Value::Reference(place), public.clone());
            for foreign in [link(key(3)), place] {
                let mut value = foreign.clone();
                rename_rows(&mut value, &mut Rows::new(), handle);
                assert_ne!(value, foreign);
            }
            named
        });
        assert!(first.iter().all(|name| !second.contains(name)));

        let session = Session::authenticated(
            "ada".into(),
            public.clone(),
            Clearance::new(
                &make_principal(0, &[Atom::User("ada".into())]),
                &[],
                MemoPosition::default(),
                None,
            ),
            vec![],
            vec![],
            0,
        );
        let mut world = World::default();
        world.rows.insert(key(2), row(text("mine")));
        receive(&mut world, &session, handles[0], rows, &mut labels).unwrap();
        let read = |n| world.referenced(&session, &key(n)).unwrap().clone();
        assert_eq!(read(1), row(link(key(2))));
        assert_eq!(read(2), row(text("mine")));
        assert!(!world.references.contains_key(&key(2)));
    }
}
