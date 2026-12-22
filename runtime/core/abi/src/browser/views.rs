//! Encodes view edits inside the subscription's opaque row payload.

use super::*;
use commonfabric_core_exec::client::views::{Changes, Edit};
use commonfabric_core_kernel::Label;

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
                            if let Some(reason) = field.reason {
                                out.byte(2)?;
                                super::reason(out, reason)?;
                            } else {
                                out.byte(u8::from(field.wrapped))?;
                                server::optional_value(out, field.value.as_ref(), 0)?;
                            }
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

pub(super) fn read(input: &mut Reader) -> Result<Changes> {
    read_edits(input)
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
            let field = commonfabric_core_exec::client::views::Field {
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
