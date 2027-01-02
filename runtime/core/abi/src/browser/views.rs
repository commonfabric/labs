//! Encodes view edits inside the subscription's opaque row payload.

use super::*;
use commonfabric_core_exec::client::{
    ListChange, ListChanges, ListPlace, ListStep, ListValue, SessionResult, TabChanges,
    views::{Changes, Edit, Field},
};
use commonfabric_core_ir::identity::SiteId;
use commonfabric_core_kernel::Label;
use commonfabric_core_protocol::payload;
use commonfabric_core_store::schema::projection::{Creation, Place};

#[cfg(any(feature = "tooling", test))]
pub(crate) fn write(
    out: &mut Writer,
    views: &Changes,
    expose: &dyn Fn(&Label) -> Label,
) -> Result<()> {
    write_views(out, views, expose, false)
}

pub(super) fn write_views(
    out: &mut Writer,
    views: &Changes,
    expose: &dyn Fn(&Label) -> Label,
    compact: bool,
) -> Result<()> {
    let mut classes = std::collections::BTreeMap::<Label, u32>::new();
    let mut label = |out: &mut Writer, value: &Label| class(out, &mut classes, expose(value));
    count(out, views.len())?;
    for ((view, slot), edits) in views {
        out.u32(view.0)?;
        out.u32(*slot)?;
        count(out, edits.len())?;
        for (index, edit) in edits.iter().enumerate() {
            match edit {
                Edit::Existence(v) => {
                    out.byte(3)?;
                    label(out, v)?;
                }
                Edit::Reason(reason) => {
                    out.byte(5)?;
                    super::optional_reason(out, *reason)?;
                }
                Edit::Remove(id) => {
                    out.byte(0)?;
                    out.bytes(id.as_bytes())?;
                }
                Edit::Place { id, at } => {
                    out.byte(1)?;
                    out.bytes(id.as_bytes())?;
                    out.u32(*at)?;
                }
                Edit::Update {
                    support,
                    id,
                    label: row,
                    fields,
                } => {
                    if compact
                        && support.is_none()
                        && matches!(edits[..index].last(), Some(Edit::Place { id: placed, .. }) if placed == id)
                    {
                        out.byte(payload::PLACED_UPDATE)?;
                    } else {
                        out.byte(if support.is_some() { 4 } else { 2 })?;
                        out.bytes(id.as_bytes())?;
                    }
                    if let Some(relation) = support {
                        out.u32(relation.0)?;
                    }
                    out.byte(u8::from(row.is_some()))?;
                    if let Some(v) = row {
                        label(out, v)?;
                    }
                    count(out, fields.len())?;
                    for (id, field) in fields {
                        out.u32(*id)?;
                        if compact
                            && let Some(field) = field
                            && let [class] = field.labels.as_slice()
                            && field.references.is_empty()
                        {
                            single_label(out, field)?;
                            label(out, class)?;
                            continue;
                        }
                        out.byte(u8::from(field.is_some()))?;
                        if let Some(field) = field {
                            field_value(out, field)?;
                            count(out, field.labels.len())?;
                            for v in &field.labels {
                                label(out, v)?;
                            }
                            count(out, field.references.len())?;
                            for (id, r) in &field.references {
                                out.bytes(id)?;
                                out.u32(r.0)?;
                            }
                        }
                    }
                }
            }
        }
    }
    Ok(())
}

/// Writes the number of a label, and the label itself where it is used first.
pub(super) fn class(
    out: &mut Writer,
    classes: &mut std::collections::BTreeMap<Label, u32>,
    label: Label,
) -> Result<()> {
    if let Some(&index) = classes.get(&label) {
        return out.u32(index);
    }
    if classes.len() >= MAX_ITEMS {
        return Err(Error::Limit);
    }
    let index = classes.len() as u32;
    out.u32(index)?;
    evidence::encode(out, &label)?;
    classes.insert(label, index);
    Ok(())
}

/// Encodes each string independently. UTF-16 preserves unpaired surrogates
/// and bounds the size of strings whose UTF-8 representation is longer.
fn single_label(out: &mut Writer, field: &Field) -> Result<()> {
    if field.reason.is_none()
        && let Some(commonfabric_core_store::schema::Value::Text(bytes)) = &field.value
        && let Ok(text) = std::str::from_utf8(bytes)
    {
        let units = text.encode_utf16().count();
        if units > commonfabric_core_protocol::MAX_STRING_UNITS {
            return Err(Error::Limit);
        }
        if bytes.len() <= units * 2 {
            out.byte(if field.wrapped {
                payload::WRAPPED_TEXT
            } else {
                payload::TEXT
            })?;
            return blob_out(out, bytes);
        }
    }
    out.byte(payload::SINGLE_LABEL)?;
    field_value(out, field)
}

/// Writes a field's value, or the reason that it has none.
pub(crate) fn field_value(out: &mut Writer, field: &Field) -> Result<()> {
    if let Some(reason) = field.reason {
        out.byte(2)?;
        return super::reason(out, reason);
    }
    out.byte(u8::from(field.wrapped))?;
    server::optional_value(out, field.value.as_ref(), 0)
}

pub(super) fn read(input: &mut Reader) -> Result<Changes> {
    read_edits(input)
}

/// The tag of an edit for an instance whose verb the event's handler called. It
/// has the instance and one of the two other edits.
pub(super) const CALLED: u8 = 6;

/// Writes what one event left in its tab (CLIENT-54) as edits of a frame: the
/// fields with tag 4, and with tag 5 the lists and the fields whose values the
/// tab does not get. An instance that the handler called has them behind
/// [`CALLED`]. Each is one blob, so a reader of the other edits can skip it.
pub(super) fn write_session(
    frame: &mut Writer,
    result: &SessionResult,
    expose: &dyn Fn(&Label) -> Label,
) -> Result<()> {
    let start = || {
        let mut body = Writer::payload();
        server::identifier(&mut body, &result.event)?;
        body.bytes(&result.plan.0)?;
        Ok::<_, Error>(body)
    };
    let mut edit = |tag, body: Writer| {
        let body = body.finish();
        let Some(instance) = &result.called else {
            frame.byte(tag)?;
            return blob_out(frame, &body);
        };
        let mut called = Writer::payload();
        called.bytes(instance)?;
        called.byte(tag)?;
        blob_out(&mut called, &body)?;
        count(&mut called, result.changes.given.len())?;
        for slot in &result.changes.given {
            called.u32(slot.relation.0)?;
            called.u32(slot.field.0)?;
        }
        frame.byte(CALLED)?;
        blob_out(frame, &called.finish())
    };
    if let Some(fields) = &result.changes.fields {
        let mut body = start()?;
        count(&mut body, fields.len())?;
        for (slot, value) in fields {
            body.u32(slot.relation.0)?;
            body.u32(slot.field.0)?;
            tab_value(&mut body, value, expose)?;
        }
        edit(4, body)?;
    }
    if in_lists(&result.changes) {
        let mut body = start()?;
        body.byte(u8::from(result.changes.lists.is_some()))?;
        if let Some(lists) = &result.changes.lists {
            write_lists(&mut body, lists, expose)?;
        }
        count(&mut body, result.changes.kept.len())?;
        for (slot, _) in &result.changes.kept {
            body.u32(slot.relation.0)?;
            body.u32(slot.field.0)?;
        }
        edit(5, body)?;
    }
    Ok(())
}

/// The number of edits that [`write_session`] writes.
pub(super) fn session_edits(result: &SessionResult) -> usize {
    let changes = &result.changes;
    usize::from(changes.fields.is_some()) + usize::from(in_lists(changes))
}

/// Whether there is something to say with tag 5.
fn in_lists(changes: &TabChanges) -> bool {
    changes.lists.is_some() || !changes.kept.is_empty()
}

/// Writes a value of the tab with its labels.
fn tab_value(out: &mut Writer, value: &Field, expose: &dyn Fn(&Label) -> Label) -> Result<()> {
    field_value(out, value)?;
    count(out, value.labels.len())?;
    for label in &value.labels {
        evidence::encode(out, &expose(label))?;
    }
    count(out, value.references.len())?;
    for (id, relation) in &value.references {
        out.bytes(id)?;
        out.u32(relation.0)?;
    }
    Ok(())
}

/// Charges each visible atom at the larger of its stated and redacted sizes.
/// A later delivery can have a different reader (CLIENT-89). This label is
/// only for measuring the answer.
fn budget_label(label: &Label) -> Label {
    use commonfabric_core_kernel::{Atom, IntegrityAtom};
    use evidence::Binary;

    let widen = |atom: &mut Atom| {
        if matches!(
            atom,
            Atom::Expires(_) | Atom::Ttl(_) | Atom::Redacted { .. }
        ) {
            return;
        }
        let mut out = Writer::payload();
        // A redacted atom has a tag followed by a 32-byte digest.
        if atom.write(&mut out).is_ok() && out.finish().len() < 33 {
            *atom = Atom::Redacted { digest: [0; 32] };
        }
    };
    let mut bound = label.clone();
    for atom in bound.confidentiality.iter_mut().flatten() {
        widen(atom);
    }
    for witness in &mut bound.integrity {
        if let IntegrityAtom::PolicyCertified {
            enforcer: Some(atom),
            ..
        } = witness
        {
            widen(atom);
        }
    }
    bound
}

/// Bounds the list changes for every reader. The server also keeps the
/// evidence for values that it cannot send.
pub fn list_change_bytes(lists: &ListChanges) -> Option<usize> {
    let mut out = Writer::payload();
    write_lists(&mut out, lists, &budget_label).ok()?;
    withheld_labels(&mut out, lists).ok()?;
    Some(out.finish().len())
}

pub(super) fn withheld_labels(out: &mut Writer, lists: &ListChanges) -> Result<()> {
    for (_, list) in lists {
        if let Some(label) = &list.withheld {
            evidence::encode(out, label)?;
        }
        for step in &list.steps {
            if let ListStep::Put { fields, .. } = step {
                for (_, field) in fields {
                    if let ListValue::Withheld(label) = field {
                        evidence::encode(out, label)?;
                    }
                }
            }
        }
    }
    Ok(())
}

fn write_lists(
    out: &mut Writer,
    lists: &ListChanges,
    expose: &dyn Fn(&Label) -> Label,
) -> Result<()> {
    count(out, lists.len())?;
    for (relation, list) in lists {
        out.u32(relation.0)?;
        evidence::encode(out, &expose(&list.label))?;
        out.byte(u8::from(list.withheld.is_some()))?;
        count(out, list.steps.len())?;
        for step in &list.steps {
            let (id, place, fields) = match step {
                ListStep::Remove { id } => {
                    out.byte(0)?;
                    out.bytes(id)?;
                    continue;
                }
                ListStep::Put { id, place, fields } => (id, place, fields),
            };
            out.byte(match place {
                ListPlace::Kept => 1,
                ListPlace::New(_) => 2,
                ListPlace::After(_) => 3,
            })?;
            out.bytes(id)?;
            match place {
                ListPlace::Kept => {}
                ListPlace::New(made) => {
                    out.bytes(&made.site.0)?;
                    out.u64(Place::join(made.place, made.ordinal))?;
                }
                ListPlace::After(previous) => out.bytes(previous)?,
            }
            count(out, fields.len())?;
            for (field, value) in fields {
                out.u32(field.0)?;
                match value {
                    ListValue::Withheld(_) => out.byte(0)?,
                    ListValue::Stated(value) => {
                        out.byte(1)?;
                        tab_value(out, value, expose)?;
                    }
                }
            }
        }
    }
    Ok(())
}

/// Reads an edit of [`write_session`] behind the tag [`CALLED`].
pub(super) fn read_called(frame: &mut Reader) -> Result<SessionResult> {
    let mut body = Reader::payload(payload::blob(frame)?);
    let instance = body.fixed()?;
    let tag = body.byte()?;
    if !matches!(tag, 4 | 5) {
        return Err(Error::Encoding);
    }
    let mut result = read_session(tag, &mut body)?;
    let given = ascending(&mut body, 8, |input| Ok((read_slot(input)?, ())))?;
    result.changes.given = given.into_iter().map(|(slot, ())| slot).collect();
    body.finish()?;
    Ok(SessionResult {
        called: Some(instance),
        ..result
    })
}

fn read_slot(input: &mut Reader) -> Result<FieldUse> {
    Ok(FieldUse {
        relation: RelationId(input.u32()?),
        field: FieldId(input.u32()?),
    })
}

/// Reads an edit of [`write_session`] behind its tag.
pub(super) fn read_session(tag: u8, frame: &mut Reader) -> Result<SessionResult> {
    let mut body = Reader::payload(payload::blob(frame)?);
    let input = &mut body;
    let event = identifier(input)?.to_vec();
    let plan = PlanHash(input.fixed()?);
    let mut changes = TabChanges::default();
    let slot = read_slot;
    if tag == 4 {
        changes.fields = Some(ascending(input, 9, |input| {
            Ok((slot(input)?, read_tab_value(input)?))
        })?);
    } else {
        changes.lists = match input.byte()? {
            0 => None,
            1 => Some(read_lists(input)?),
            _ => return Err(Error::Encoding),
        };
        changes.kept = ascending(input, 8, |input| Ok((slot(input)?, Label::default())))?;
        if !in_lists(&changes) {
            return Err(Error::Encoding);
        }
    }
    body.finish()?;
    Ok(SessionResult {
        event,
        called: None,
        plan,
        changes,
    })
}

fn read_tab_value(input: &mut Reader) -> Result<Field> {
    let (wrapped, reason, value) = payload::field_value(input)?;
    let labels = list(input, evidence::decode)?;
    if reason.is_some() && labels.len() != 1 {
        return Err(Error::Encoding);
    }
    let references = ascending(input, 36, |input| {
        Ok((input.fixed()?, RelationId(input.u32()?)))
    })?;
    Ok(Field {
        wrapped,
        reason,
        value,
        labels,
        references: references.into_iter().collect(),
    })
}

fn read_lists(input: &mut Reader) -> Result<ListChanges> {
    ascending(input, 13, |input| {
        let relation = RelationId(input.u32()?);
        let label = evidence::decode(input)?;
        let withheld = match input.byte()? {
            0 => None,
            1 => Some(Label::default()),
            _ => return Err(Error::Encoding),
        };
        let steps = payload::entries(input, 33, |input| {
            let tag = input.byte()?;
            let id = input.fixed()?;
            let place = match tag {
                0 => return Ok(ListStep::Remove { id }),
                1 => ListPlace::Kept,
                2 => {
                    let site = SiteId(input.fixed()?);
                    let (place, ordinal) = Place::split(input.u64()?);
                    ListPlace::New(Creation {
                        site,
                        ordinal,
                        place,
                    })
                }
                3 => ListPlace::After(input.fixed()?),
                _ => return Err(Error::Encoding),
            };
            let fields = ascending(input, 5, |input| {
                let field = FieldId(input.u32()?);
                let value = match input.byte()? {
                    0 => ListValue::Withheld(Label::default()),
                    1 => ListValue::Stated(read_tab_value(input)?),
                    _ => return Err(Error::Encoding),
                };
                Ok((field, value))
            })?;
            Ok(ListStep::Put { id, place, fields })
        })?;
        if withheld.is_some() && !steps.is_empty() {
            return Err(Error::Encoding);
        }
        let list = ListChange {
            label,
            steps,
            withheld,
        };
        Ok((relation, list))
    })
}

/// Reads entries whose keys strictly ascend, so a table has one encoding.
fn ascending<K: Ord, V>(
    input: &mut Reader,
    min_bytes: usize,
    entry: impl FnMut(&mut Reader) -> Result<(K, V)>,
) -> Result<Vec<(K, V)>> {
    let entries = payload::entries(input, min_bytes, entry)?;
    if entries.windows(2).any(|pair| pair[0].0 >= pair[1].0) {
        return Err(Error::Encoding);
    }
    Ok(entries)
}

#[test]
fn compact_windows_keep_each_fields_own_value_and_label() {
    use commonfabric_core_ir::identity::Id;
    use commonfabric_core_kernel::Atom;
    use commonfabric_core_store::schema::Value;

    let id = Id::from_bytes([1; 32]);
    let other = Id::from_bytes([2; 32]);
    let secret = Label {
        confidentiality: vec![vec![Atom::User("ada".into())]],
        ..Default::default()
    };
    let field = |value, label, wrapped| {
        Some(Field {
            wrapped,
            reason: None,
            value: Some(value),
            labels: vec![label],
            references: Default::default(),
        })
    };
    let encode = |guess: &[u8], compact| {
        let text = "\u{feff}hello 🐸".as_bytes();
        let mut reference = field(Value::Ref([3; 32]), secret.clone(), false).unwrap();
        reference.references.insert([3; 32], RelationId(7));
        let edits = vec![
            Edit::Reason(Some(UnavailableReason::Pending)),
            Edit::Reason(None),
            Edit::Place { id, at: 0 },
            Edit::Update {
                support: None,
                id,
                label: Some(secret.clone()),
                fields: [
                    (0, field(Value::Text(text.to_vec()), secret.clone(), true)),
                    (
                        1,
                        field(Value::Text(guess.to_vec()), Label::default(), false),
                    ),
                    (
                        2,
                        field(Value::Text(vec![0xed, 0xa0, 0x80]), secret.clone(), false),
                    ),
                    (
                        3,
                        field(
                            Value::Text("東京".as_bytes().to_vec()),
                            secret.clone(),
                            false,
                        ),
                    ),
                    (4, Some(reference)),
                    (5, None),
                ]
                .into(),
            },
            Edit::Place { id: other, at: 1 },
            Edit::Update {
                support: None,
                id,
                label: None,
                fields: [(5, field(Value::Bool(true), secret.clone(), false))].into(),
            },
        ];
        let sent = Changes::from([((ViewId(1), 0), edits)]);
        let mut out = Writer::payload();
        out.u32(0).unwrap();
        write_views(&mut out, &sent, &Label::clone, compact).unwrap();
        let bytes = out.finish();
        let mut input = Reader::payload(&bytes[4..]);
        assert_eq!(read(&mut input).unwrap(), sent);
        input.finish().unwrap();
        #[cfg(feature = "tooling")]
        assert_eq!(
            commonfabric_core_protocol::resolve::released_rows(&bytes, false).unwrap(),
            [[1; 32], [1; 32], [3; 32], [3; 32], [2; 32], [1; 32]]
        );
        bytes.len()
    };
    let same = "\u{feff}hello 🐸".as_bytes();
    let different = "\u{feff}world 🐸".as_bytes();
    assert_eq!(encode(same, true), encode(different, true));
    assert!(encode(same, true) < encode(same, false));
}

#[test]
fn a_placed_update_needs_a_placement_in_the_same_window() {
    let mut out = Writer::payload();
    for word in [2, 1, 0, 1] {
        out.u32(word).unwrap();
    }
    out.byte(1).unwrap();
    out.bytes(&[1; 32]).unwrap();
    for word in [0, 2, 0, 1] {
        out.u32(word).unwrap();
    }
    out.byte(payload::PLACED_UPDATE).unwrap();
    out.byte(0).unwrap();
    out.u32(0).unwrap();
    assert!(read(&mut Reader::payload(&out.finish())).is_err());
}

#[test]
fn view_edits_reject_duplicate_classes_and_unordered_references() {
    let prefix = |n| {
        let mut out = Writer::payload();
        for word in [1, 1, 0, n] {
            out.u32(word).unwrap();
        }
        out
    };
    let mut out = prefix(2);
    for i in 0..2 {
        out.byte(3).unwrap();
        out.u32(i).unwrap();
        evidence::encode(&mut out, &Label::default()).unwrap();
    }
    assert!(read(&mut Reader::payload(&out.finish())).is_err());
    for second in [0, 1] {
        let mut out = prefix(1);
        out.byte(2).unwrap();
        out.bytes(&[0; 32]).unwrap();
        out.byte(0).unwrap();
        out.u32(1).unwrap();
        out.u32(0).unwrap();
        out.bytes(&[1, 0, 0]).unwrap();
        out.u32(0).unwrap();
        out.u32(2).unwrap();
        for id in [1, second] {
            out.bytes(&[id; 32]).unwrap();
            out.u32(0).unwrap();
        }
        assert!(read(&mut Reader::payload(&out.finish())).is_err());
    }
}

#[test]
fn a_field_carries_a_reason_and_one_label_instead_of_a_value() {
    use commonfabric_core_kernel::Atom;
    let secret = Label {
        confidentiality: vec![vec![Atom::User("ada".into())]],
        ..Default::default()
    };
    for reason in [
        UnavailableReason::Pending,
        UnavailableReason::Syncing,
        UnavailableReason::Refused,
        UnavailableReason::Error,
        UnavailableReason::Obsolete,
    ] {
        let changes = |labels| {
            let field = Field {
                wrapped: false,
                reason: Some(reason),
                value: None,
                labels,
                references: Default::default(),
            };
            let edit = Edit::Update {
                support: None,
                id: commonfabric_core_ir::identity::Id::from_bytes([1; 32]),
                label: Some(Label::default()),
                fields: [(4, Some(field))].into(),
            };
            Changes::from([((ViewId(1), 0), vec![edit])])
        };
        let sent = changes(vec![secret.clone()]);
        let mut out = Writer::payload();
        write(&mut out, &sent, &Label::clone).unwrap();
        assert_eq!(read(&mut Reader::payload(&out.finish())).unwrap(), sent);
        for labels in [vec![], vec![secret.clone(), Label::default()]] {
            let mut out = Writer::payload();
            write(&mut out, &changes(labels), &Label::clone).unwrap();
            assert!(read(&mut Reader::payload(&out.finish())).is_err());
        }
    }
}

#[test]
fn a_list_gets_a_reason_and_loses_it_again() {
    for reason in [
        None,
        Some(UnavailableReason::Pending),
        Some(UnavailableReason::Error),
    ] {
        let sent = Changes::from([((ViewId(1), 0), vec![Edit::Reason(reason)])]);
        let mut out = Writer::payload();
        write(&mut out, &sent, &Label::clone).unwrap();
        assert_eq!(read(&mut Reader::payload(&out.finish())).unwrap(), sent);
    }
}

#[test]
fn view_edits_limit_classes_across_view_boundaries() {
    use commonfabric_core_kernel::Atom;
    let mut out = Writer::payload();
    for word in [2, 1, 0, MAX_ITEMS as u32] {
        out.u32(word).unwrap();
    }
    for i in 0..MAX_ITEMS {
        out.byte(3).unwrap();
        out.u32(i as u32).unwrap();
        let label = Label {
            confidentiality: vec![vec![Atom::Expires(i as u64)]],
            ..Default::default()
        };
        evidence::encode(&mut out, &label).unwrap();
    }
    for word in [2, 0, 1] {
        out.u32(word).unwrap();
    }
    out.byte(3).unwrap();
    out.u32(MAX_ITEMS as u32).unwrap();
    evidence::encode(&mut out, &Label::default()).unwrap();
    assert!(matches!(
        read(&mut Reader::payload(&out.finish())),
        Err(Error::Limit)
    ));
}

/// A page that was open before its server was replaced reads these bytes with the
/// core that it has, and a new core reads them from an earlier server. They are
/// written out here so that a change of the encoder cannot change them unseen.
#[test]
fn the_values_of_the_events_own_instance_keep_their_bytes() {
    use commonfabric_core_store::schema;
    let mut body = vec![];
    body.extend([3, 0, 0, 0, 7, 8, 9]); // The event.
    body.extend([5; 32]); // The plan.
    body.extend([1, 0, 0, 0]); // One value.
    body.extend([3, 0, 0, 0, 1, 0, 0, 0]); // Its relation and field.
    body.extend([1, 1, 1, 1]); // Wrapped, present, a boolean, true.
    body.extend([1, 0, 0, 0]); // One label.
    body.extend([8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]); // No clause and no claim.
    body.extend([1, 0, 0, 0]); // One reference: the row and its relation.
    body.extend([9; 32]);
    body.extend([2, 0, 0, 0]);
    let mut bytes = vec![4];
    bytes.extend(u32::try_from(body.len()).unwrap().to_le_bytes());
    bytes.extend(body);

    let value = Field {
        wrapped: true,
        reason: None,
        value: Some(schema::Value::Bool(true)),
        labels: vec![Label::default()],
        references: [([9; 32], RelationId(2))].into(),
    };
    let slot = FieldUse {
        relation: RelationId(3),
        field: FieldId(1),
    };
    let result = SessionResult {
        event: vec![7, 8, 9],
        called: None,
        plan: PlanHash([5; 32]),
        changes: TabChanges {
            fields: Some(vec![(slot, value)]),
            ..Default::default()
        },
    };
    assert_eq!(encoded(&result), bytes);
    assert_eq!(decoded(&bytes).unwrap(), result);
}

#[cfg(test)]
fn encoded(result: &SessionResult) -> Vec<u8> {
    let mut out = Writer::payload();
    write_session(&mut out, result, &Label::clone).unwrap();
    out.finish()
}

#[cfg(test)]
fn decoded(bytes: &[u8]) -> Result<SessionResult> {
    let mut input = Reader::payload(bytes);
    let result = match input.byte()? {
        CALLED => read_called(&mut input)?,
        tag => read_session(tag, &mut input)?,
    };
    input.finish()?;
    Ok(result)
}

#[test]
fn a_session_result_keeps_its_values_and_labels() {
    use commonfabric_core_kernel::Atom;
    use commonfabric_core_store::schema;
    let slot = |field| FieldUse {
        relation: RelationId(3),
        field: FieldId(field),
    };
    let field = |value, labels, references: &[([u8; 32], RelationId)]| Field {
        wrapped: value != Some(schema::Value::Bool(true)),
        reason: None,
        value,
        labels,
        references: references.iter().copied().collect(),
    };
    let secret = Label {
        confidentiality: vec![vec![Atom::User("ada".into())]],
        ..Default::default()
    };
    let result = SessionResult {
        event: vec![7; 24],
        called: Some([6; 32]),
        plan: PlanHash([5; 32]),
        changes: TabChanges {
            fields: Some(vec![
                (
                    slot(1),
                    field(
                        Some(schema::Value::Ref([9; 32])),
                        vec![Label::default()],
                        &[([9; 32], RelationId(2))],
                    ),
                ),
                (
                    slot(2),
                    field(Some(schema::Value::Bool(true)), vec![secret], &[]),
                ),
            ]),
            ..Default::default()
        },
    };
    let bytes = encoded(&result);
    assert_eq!(decoded(&bytes).unwrap(), result);
    assert!(decoded(&bytes[..bytes.len() - 1]).is_err());

    // The edit for the event's own instance names no instance. A browser that
    // knows only this form can read it.
    let own = SessionResult {
        called: None,
        ..result.clone()
    };
    let own_bytes = encoded(&own);
    assert_eq!(decoded(&own_bytes).unwrap(), own);
    let inner = [&[6; 32], &own_bytes[..], &[0; 4]].concat();
    let length = u32::try_from(inner.len()).unwrap().to_le_bytes();
    assert_eq!(bytes, [&[CALLED], &length[..], &inner[..]].concat());
    // A called instance does not contain another one.
    let nested = [&[7; 32], &bytes[..], &[0; 4]].concat();
    let length = u32::try_from(nested.len()).unwrap().to_le_bytes();
    let nested = [&[CALLED], &length[..], &nested[..]].concat();
    assert!(matches!(decoded(&nested), Err(Error::Encoding)));

    // It also says which fields the called verbs wrote.
    let mut given = result.clone();
    given.changes.given = vec![slot(1), slot(4)];
    assert_eq!(decoded(&encoded(&given)).unwrap(), given);
    given.changes.given.reverse();
    assert!(matches!(decoded(&encoded(&given)), Err(Error::Encoding)));

    // Each table has one order.
    let mut turned = result.clone();
    turned.changes.fields.as_mut().unwrap().reverse();
    assert!(matches!(decoded(&encoded(&turned)), Err(Error::Encoding)));
    let references = |ids: [u8; 2]| {
        let mut out = Writer::payload();
        out.u32(2).unwrap();
        for id in ids {
            out.bytes(&[id]).unwrap();
        }
        ascending(&mut Reader::payload(&out.finish()), 1, |input| {
            Ok((input.byte()?, ()))
        })
        .is_ok()
    };
    assert!(references([1, 2]));
    assert!(!references([2, 1]));
    assert!(!references([1, 1]));

    // A reason has one label, like that of a field in a view.
    let mut failed = result.clone();
    failed.changes.fields.as_mut().unwrap()[0].1 = Field {
        wrapped: false,
        reason: Some(UnavailableReason::Error),
        value: None,
        labels: vec![Label::default(); 2],
        references: Default::default(),
    };
    assert!(matches!(decoded(&encoded(&failed)), Err(Error::Encoding)));
    // The server allows the tab to name these rows from now on.
    #[cfg(feature = "tooling")]
    {
        let mut delta = 1u32.to_le_bytes().to_vec();
        delta.extend(&bytes);
        let named = commonfabric_core_protocol::resolve::released_rows(&delta, true).unwrap();
        assert_eq!(named, [[9; 32]; 2]);
        let mut plain = 1u32.to_le_bytes().to_vec();
        plain.extend(&own_bytes);
        let named = commonfabric_core_protocol::resolve::released_rows(&plain, true).unwrap();
        assert_eq!(named, [[9; 32]; 2]);

        // The server reads only what the browser would accept.
        let mut swapped = result.clone();
        swapped.changes.fields.as_mut().unwrap().reverse();
        let bytes = encoded(&swapped);
        assert!(decoded(&bytes).is_err());
        delta.truncate(4);
        delta.extend(&bytes);
        let named = commonfabric_core_protocol::resolve::released_rows(&delta, true);
        assert_eq!(named, None);
    }
}

#[test]
fn the_label_budget_keeps_deadlines_and_counts_hidden_enforcers() {
    use commonfabric_core_kernel::{Atom, IntegrityAtom};
    let label = |atom| Label {
        confidentiality: vec![vec![
            Atom::Expires(42),
            Atom::User("a long name for a reader".into()),
        ]],
        integrity: vec![IntegrityAtom::PolicyCertified {
            policy_id: "audit".into(),
            enforcer: Some(atom),
        }],
    };
    let stated = label(Atom::Service("test".into()));
    let projected = label(Atom::Redacted { digest: [0; 32] });
    assert_eq!(budget_label(&stated), projected);
}

/// A short principal can take more room when its identity is hidden.
#[test]
fn the_limit_counts_the_size_of_the_redacted_answer() {
    use commonfabric_core_kernel::Atom;
    let label = Label {
        confidentiality: vec![('a'..='h').map(|c| Atom::Service(c.to_string())).collect()],
        ..Default::default()
    };
    let field = ListValue::Stated(Field {
        wrapped: false,
        reason: None,
        value: None,
        labels: vec![label],
        references: Default::default(),
    });
    let step = ListStep::Put {
        id: [1; 32],
        place: ListPlace::Kept,
        fields: vec![(FieldId(1), field)],
    };
    let lists = vec![(
        RelationId(1),
        ListChange {
            steps: vec![step; 1_000],
            ..Default::default()
        },
    )];
    let size = |expose: &dyn Fn(&Label) -> Label| {
        let mut out = Writer::payload();
        write_lists(&mut out, &lists, expose).unwrap();
        out.finish().len()
    };
    let hidden = size(&|label| {
        let mut projected = label.clone();
        for atom in projected.confidentiality.iter_mut().flatten() {
            *atom = Atom::Redacted { digest: [1; 32] };
        }
        projected
    });
    assert!(size(&Label::clone) < 262_144);
    assert!(hidden > 262_144);
    assert_eq!(list_change_bytes(&lists), Some(hidden));
}

#[test]
fn the_size_of_list_changes_counts_the_preceding_rows_and_withheld_labels() {
    let step = ListStep::Put {
        id: [1; 32],
        place: ListPlace::After([2; 32]),
        fields: vec![],
    };
    let mut lists = vec![(
        RelationId(1),
        ListChange {
            steps: vec![step; 4_000],
            ..Default::default()
        },
    )];
    let large = list_change_bytes(&lists).unwrap();
    assert!(large > 262_144);
    lists[0].1.steps.truncate(3_000);
    let small = list_change_bytes(&lists).unwrap();
    assert!(small < 262_144);
    assert_eq!(large - small, 69_000);

    let private = Label::default();
    let held = ListValue::Withheld(private.clone());
    lists[0].1.steps.push(ListStep::Put {
        id: [3; 32],
        place: ListPlace::Kept,
        fields: vec![(FieldId(1), held)],
    });
    lists.push((
        RelationId(2),
        ListChange {
            withheld: Some(private.clone()),
            ..Default::default()
        },
    ));
    let mut sent = Writer::payload();
    write_lists(&mut sent, &lists, &Label::clone).unwrap();
    let mut label = Writer::payload();
    evidence::encode(&mut label, &private).unwrap();
    let total = sent.finish().len() + 2 * label.finish().len();
    assert_eq!(list_change_bytes(&lists), Some(total));
}

#[test]
fn a_session_result_keeps_the_changes_of_the_lists_in_their_order() {
    use commonfabric_core_kernel::Atom;
    use commonfabric_core_store::schema;
    let title = Field {
        wrapped: false,
        reason: None,
        value: Some(schema::Value::Text("Milk".into())),
        labels: vec![Label::default()],
        references: Default::default(),
    };
    let title = ListValue::Stated(title);
    let missing = ListValue::Withheld(Label::default());
    let put = |id, place, fields: &[(u32, &ListValue)]| ListStep::Put {
        id: [id; 32],
        place,
        fields: (fields.iter())
            .map(|(id, value)| (FieldId(*id), (*value).clone()))
            .collect(),
    };
    let made = Creation {
        site: SiteId([4; 32]),
        ordinal: 7,
        place: Some(Place::new([6; 32])),
    };
    let steps = vec![
        put(1, ListPlace::New(made), &[(1, &title), (2, &missing)]),
        ListStep::Remove { id: [2; 32] },
        put(3, ListPlace::After([1; 32]), &[]),
        put(3, ListPlace::Kept, &[(1, &title)]),
    ];
    let private = Label {
        confidentiality: vec![vec![Atom::User("ada".into())]],
        ..Default::default()
    };
    let list = |id, steps, withheld| {
        let label = private.clone();
        let list = ListChange {
            label,
            steps,
            withheld,
        };
        (RelationId(id), list)
    };
    let result = SessionResult {
        event: vec![7; 24],
        called: None,
        plan: PlanHash([5; 32]),
        changes: TabChanges {
            fields: None,
            kept: [(3, 9), (4, 1)]
                .map(|(relation, field)| {
                    let slot = FieldUse {
                        relation: RelationId(relation),
                        field: FieldId(field),
                    };
                    (slot, Label::default())
                })
                .into(),
            lists: Some(vec![
                list(3, steps, None),
                list(5, vec![], Some(Label::default())),
            ]),
            given: vec![],
        },
    };
    let bytes = encoded(&result);
    assert_eq!(decoded(&bytes).unwrap(), result);
    // Two kept fields, one withheld field and one withheld list.
    let mut label = Writer::payload();
    evidence::encode(&mut label, &Label::default()).unwrap();
    let label_bytes = label.finish().len();
    let kept = bytes.len() + 4 * label_bytes;
    assert_eq!(server::session_result_bytes(&result), Some(kept));
    assert!(decoded(&bytes[..bytes.len() - 1]).is_err());
    let mut turned = result.clone();
    turned.changes.lists.as_mut().unwrap().reverse();
    assert!(matches!(decoded(&encoded(&turned)), Err(Error::Encoding)));
    // The flag for lists, the flag for a withheld list, the step, and
    // the flag for a stated field each have their own range.
    let first = bytes.windows(32).position(|id| id == [1; 32]).unwrap();
    let lists = 1 + 4 + 4 + result.event.len() + 32;
    for (index, byte) in [
        (lists, 2),
        (first - 6, 2),
        (first - 1, 4),
        (first + 32 + 40 + 8, 2),
    ] {
        let mut invalid = bytes.clone();
        invalid[index] = byte;
        assert!(
            matches!(decoded(&invalid), Err(Error::Encoding)),
            "byte {index}"
        );
    }
    let mut unordered = result.clone();
    let step = &mut unordered.changes.lists.as_mut().unwrap()[0].1.steps[0];
    let ListStep::Put { fields, .. } = step else {
        unreachable!()
    };
    fields.reverse();
    assert!(matches!(
        decoded(&encoded(&unordered)),
        Err(Error::Encoding)
    ));
    let mut empty = bytes[..=lists].to_vec();
    empty[lists] = 0;
    empty.extend(0u32.to_le_bytes());
    let len = (empty.len() - 5) as u32;
    empty[1..5].copy_from_slice(&len.to_le_bytes());
    assert!(matches!(decoded(&empty), Err(Error::Encoding)));
    // The answer can leave out a value and state no lists, and has to say one.
    let mut alone = result.clone();
    alone.changes.lists = None;
    assert_eq!(decoded(&encoded(&alone)).unwrap(), alone);
    assert_eq!(
        server::session_result_bytes(&alone),
        Some(encoded(&alone).len() + 2 * label_bytes)
    );
    alone.changes.kept.reverse();
    assert!(matches!(decoded(&encoded(&alone)), Err(Error::Encoding)));
    // A withheld list says nothing about its rows.
    let mut told = result.clone();
    told.changes.lists.as_mut().unwrap()[0].1.withheld = Some(private.clone());
    assert!(matches!(decoded(&encoded(&told)), Err(Error::Encoding)));
    // The server allows the tab to name these rows from now on.
    #[cfg(feature = "tooling")]
    {
        let mut delta = 1u32.to_le_bytes().to_vec();
        delta.extend(&bytes);
        let named = commonfabric_core_protocol::resolve::released_rows(&delta, true).unwrap();
        assert_eq!(named, [1, 2, 3, 1, 3].map(|id| [id; 32]));
    }
}
