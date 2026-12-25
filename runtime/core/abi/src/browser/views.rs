//! Encodes view edits inside the subscription's opaque row payload.

use super::*;
use commonfabric_core_exec::client::{
    SessionResult,
    views::{Changes, Edit, Field},
};
use commonfabric_core_kernel::Label;
use commonfabric_core_protocol::payload;

pub(crate) fn write(
    out: &mut Writer,
    views: &Changes,
    expose: &dyn Fn(&Label) -> Label,
) -> Result<()> {
    let mut classes = std::collections::BTreeMap::<Label, u32>::new();
    let mut label = |out: &mut Writer, value: &Label| {
        let exposed = expose(value);
        if let Some(&index) = classes.get(&exposed) {
            return out.u32(index);
        }
        if classes.len() >= MAX_ITEMS {
            return Err(Error::Limit);
        }
        count(out, classes.len())?;
        classes.insert(exposed.clone(), classes.len() as u32);
        evidence::encode(out, &exposed)
    };
    count(out, views.len())?;
    for ((view, slot), edits) in views {
        out.u32(view.0)?;
        out.u32(*slot)?;
        count(out, edits.len())?;
        for edit in edits {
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
                    out.byte(if support.is_some() { 4 } else { 2 })?;
                    out.bytes(id.as_bytes())?;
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

/// Writes the session values that one event left in its tab (CLIENT-54), after
/// the tag that says whose they are. They are one blob, so a reader of the other
/// edits can skip them.
pub(super) fn write_session(
    frame: &mut Writer,
    result: &SessionResult,
    expose: &dyn Fn(&Label) -> Label,
) -> Result<()> {
    frame.byte(if result.called.is_some() { 5 } else { 4 })?;
    let mut body = Writer::payload();
    let out = &mut body;
    server::identifier(out, &result.event)?;
    if let Some(instance) = &result.called {
        out.bytes(instance)?;
    }
    out.bytes(&result.plan.0)?;
    count(out, result.values.len())?;
    for (slot, value) in &result.values {
        out.u32(slot.relation.0)?;
        out.u32(slot.field.0)?;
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
    }
    blob_out(frame, &body.finish())
}

/// Reads what `write_session` wrote after the tag. `called` says that the tag
/// was the one for an instance whose verb the handler called.
pub(super) fn read_session(frame: &mut Reader, called: bool) -> Result<SessionResult> {
    let mut body = Reader::payload(payload::blob(frame)?);
    let input = &mut body;
    let event = identifier(input)?.to_vec();
    let called = called.then(|| input.fixed()).transpose()?;
    let plan = PlanHash(input.fixed()?);
    let values = ascending(input, 9, |input| {
        let slot = FieldUse {
            relation: RelationId(input.u32()?),
            field: FieldId(input.u32()?),
        };
        let (wrapped, reason, value) = payload::field_value(input)?;
        let labels = list(input, evidence::decode)?;
        if reason.is_some() && labels.len() != 1 {
            return Err(Error::Encoding);
        }
        let references = ascending(input, 36, |input| {
            Ok((input.fixed()?, RelationId(input.u32()?)))
        })?;
        let value = Field {
            wrapped,
            reason,
            value,
            labels,
            references: references.into_iter().collect(),
        };
        Ok((slot, value))
    })?;
    body.finish()?;
    Ok(SessionResult {
        event,
        called,
        plan,
        values,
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
        values: vec![(slot, value)],
    };
    let mut out = Writer::payload();
    write_session(&mut out, &result, &Label::clone).unwrap();
    assert_eq!(out.finish(), bytes);
    let mut input = Reader::payload(&bytes[1..]);
    assert_eq!(read_session(&mut input, false).unwrap(), result);
    input.finish().unwrap();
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
        values: vec![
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
        ],
    };
    let decode = |bytes: &[u8]| {
        let mut input = Reader::payload(bytes);
        let called = match input.byte()? {
            4 => false,
            5 => true,
            _ => return Err(Error::Encoding),
        };
        let result = read_session(&mut input, called)?;
        input.finish().map(|()| result)
    };
    let mut out = Writer::payload();
    write_session(&mut out, &result, &Label::clone).unwrap();
    let bytes = out.finish();
    assert_eq!(decode(&bytes).unwrap(), result);
    assert!(decode(&bytes[..bytes.len() - 1]).is_err());

    // The entry for the event's own instance names no instance. A browser that
    // knows only this form can read it.
    let own = SessionResult {
        called: None,
        ..result.clone()
    };
    let mut out = Writer::payload();
    write_session(&mut out, &own, &Label::clone).unwrap();
    let own_bytes = out.finish();
    assert_eq!(decode(&own_bytes).unwrap(), own);
    // The tag, the length of the entry, and the event with its own length.
    let start = 1 + 4 + 4 + 24;
    assert_eq!((bytes[0], &bytes[start..start + 32]), (5, &[6; 32][..]));
    assert_eq!(own_bytes[start..], bytes[start + 32..]);

    // Each table has one order.
    let mut turned = result.clone();
    turned.values.reverse();
    let mut out = Writer::payload();
    write_session(&mut out, &turned, &Label::clone).unwrap();
    assert!(matches!(decode(&out.finish()), Err(Error::Encoding)));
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
    failed.values[0].1 = Field {
        wrapped: false,
        reason: Some(UnavailableReason::Error),
        value: None,
        labels: vec![Label::default(); 2],
        references: Default::default(),
    };
    let mut out = Writer::payload();
    write_session(&mut out, &failed, &Label::clone).unwrap();
    assert!(matches!(decode(&out.finish()), Err(Error::Encoding)));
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
        swapped.values.reverse();
        let mut out = Writer::payload();
        write_session(&mut out, &swapped, &Label::clone).unwrap();
        let bytes = out.finish();
        assert!(decode(&bytes).is_err());
        delta.truncate(4);
        delta.extend(&bytes);
        let named = commonfabric_core_protocol::resolve::released_rows(&delta, true);
        assert_eq!(named, None);
    }
}
