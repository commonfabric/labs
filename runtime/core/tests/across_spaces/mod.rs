use std::collections::BTreeMap;

use commonfabric_core_exec::{
    across::bind,
    instances::{Field, Shape},
};
use commonfabric_core_ir::plan::*;
use commonfabric_core_store::schema::key::Kind;

fn field(name: &str) -> Field {
    Field {
        name: Some(ExportName {
            current: name.into(),
            former: Default::default(),
        }),
        ..Field::required(Kind::Int)
    }
}

fn shapes() -> (Shape, Shape) {
    let reader = Shape {
        fields: [(FieldId(1), field("score")), (FieldId(2), field("group"))].into(),
        ..Default::default()
    };
    let mut renamed = field("points");
    renamed.name.as_mut().unwrap().former.insert("score".into());
    let source = Shape {
        fields: [(FieldId(7), field("group")), (FieldId(9), renamed)].into(),
        ..Default::default()
    };
    (reader, source)
}

#[test]
fn separate_locks_resolve_once_and_refuse_incompatible_exports() {
    let (reader, source) = shapes();
    assert_eq!(
        bind(&reader, &source).unwrap(),
        BTreeMap::from([(FieldId(1), FieldId(9)), (FieldId(2), FieldId(7))])
    );
    for change in 0..5 {
        let mut bad = source.clone();
        let score = bad.fields.get_mut(&FieldId(9)).unwrap();
        match change {
            0 => score.kind = Kind::Bool,
            1 => score.optional = true,
            2 => bad.allow_skip = true,
            3 => score.name = None,
            _ => {
                bad.fields.insert(FieldId(3), field("score"));
            }
        }
        assert!(bind(&reader, &bad).is_err());
    }
    let mut optional = reader;
    optional.fields.get_mut(&FieldId(1)).unwrap().optional = true;
    assert!(bind(&optional, &source).is_ok());
}

#[cfg(not(target_arch = "wasm32"))]
mod native;

#[test]
fn labels_in_nested_reference_bindings_are_translated_with_deadlines() {
    use commonfabric_core_exec::{Datum, Reference, Value, across::transfer};
    use commonfabric_core_kernel::{Atom, Label, LabelDictionary};
    let mut source = LabelDictionary::new();
    let mut reader = LabelDictionary::new();
    let label = source
        .intern(Label {
            confidentiality: vec![vec![Atom::Expires(55)]],
            integrity: vec![],
        })
        .unwrap();
    reader
        .intern(Label {
            confidentiality: vec![vec![Atom::User("elsewhere".into())]],
            ..Default::default()
        })
        .unwrap();
    let reference = Datum::new(
        Value::Reference(Reference::Pattern {
            use_id: SubPlanUseId(1),
            bindings: [(InputId(7), Datum::new(Value::Int(8), label.clone()))].into(),
        }),
        source.public(),
    );
    let result = transfer(&reference, &source, &mut reader).unwrap();
    let Value::Reference(Reference::Pattern { bindings, .. }) = &*result.value else {
        panic!("Lost reference")
    };
    let delivered = &bindings[&InputId(7)].label;
    assert_eq!(
        reader.resolve(delivered).unwrap(),
        source.resolve(&label).unwrap()
    );
    assert!(reader.resolve(&label).is_err());
    assert!(source.resolve(delivered).is_err());
}

#[test]
fn a_source_audience_follows_nested_values_without_erasing_principal_evidence() {
    use commonfabric_core_exec::{Datum, Value, across::transfer_observing};
    use commonfabric_core_kernel::{Atom, IntegrityAtom, Label, LabelDictionary};
    let mut source = LabelDictionary::new();
    let mut reader = LabelDictionary::new();
    let proof = IntegrityAtom::RepresentsPrincipal {
        subject: "Ada".into(),
    };
    let original = source
        .intern(Label {
            confidentiality: vec![vec![Atom::User("Ben".into())]],
            integrity: vec![proof.clone()],
        })
        .unwrap();
    let audience = reader
        .intern(Label {
            confidentiality: vec![vec![Atom::User("Ada".into()), Atom::User("Ben".into())]],
            integrity: vec![],
        })
        .unwrap();
    let field = Datum::new(Value::Int(42), original.clone());
    let record = Datum::new(Value::Record([(1, field)].into()), source.public());
    let optional = Datum::new(Value::Some(record), source.public());
    let result = transfer_observing(&optional, &source, &mut reader, &audience).unwrap();
    let Value::Some(record) = &*result.value else {
        panic!()
    };
    let Value::Record(fields) = &*record.value else {
        panic!()
    };
    assert_eq!(result.label, audience);
    assert_eq!(record.label, audience);
    let translated = reader
        .intern(source.resolve(&original).unwrap().clone())
        .unwrap();
    let expected = reader.observe(&translated, &audience).unwrap();
    assert_eq!(fields[&1].label, expected);
    assert_eq!(
        reader.resolve(&fields[&1].label).unwrap().integrity(),
        &[proof]
    );
}
