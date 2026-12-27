//! Checks that a support row enters the visible aggregate atomically.
#![cfg(not(target_arch = "wasm32"))]

#[path = "../../tests/browser/fixture.rs"]
pub mod fixture;

use commonfabric_core_exec::{
    Value,
    client::{release::*, *},
    render::Change,
};
use commonfabric_core_verify::verify_plan;
use fixture::*;

#[test]
fn support_becomes_visible_in_one_checked_delivery() {
    let plan = fixture();
    let verified = verify_plan(&plan).unwrap();
    let first = baseline(&plan);
    let support = [confirmed(2, 1)];
    let release = Release {
        plan: &verified,
        session: &first.session,
        policy: &first.policy,
    };
    let checked = release.first(&first, &support, &[], false).unwrap();
    let mut recipient = Recipient::new(first.session.clone());
    recipient.admit(&checked).unwrap();
    let mut core = BrowserCore::default();
    core.first_with_support(first.clone(), support.to_vec(), vec![])
        .unwrap();
    let count = |core: &mut BrowserCore| {
        core.tick(0.)
            .unwrap()
            .changes
            .into_iter()
            .find_map(|c| match c {
                Change::SetHole { value, .. } => Some((*value.value).clone()),
                _ => None,
            })
    };
    assert_eq!(count(&mut core), Some(Value::Int(1)));
    let frame = Frame {
        sequence: 2,
        plans: vec![],
        settlements: vec![],
        deltas: vec![ConfirmedDelta {
            session: vec![],
            subscription: 1,
            request_id: None,
            space_position: 2,
            user_position: None,
            window: None,
            policy: Some(first.policy.clone()),
            edits: vec![RowEdit::Put(Box::new(confirmed(2, 2)))],
        }],
    };
    let delivery = CheckedFrame::check(&frame, &[], &recipient, &[(1, release)].into()).unwrap();
    assert!(commonfabric_core_abi::encode_frame(&delivery).is_some());
    core.frame(frame).unwrap();
    assert_eq!(count(&mut core), Some(Value::Int(2)));
}

#[test]
fn reconnect_after_last_unsubscribe_still_binds_the_same_principal() {
    let mut first = baseline(&fixture());
    let mut core = BrowserCore::default();
    core.first(first.clone()).unwrap();
    core.unsubscribe(1);
    first.sequence = 2;
    first.subscription.id = 2;
    first.session.id = vec![2];
    assert!(core.first(first.clone()).is_err());
    core.reconnect();
    let mut foreign = first.clone();
    foreign.session.principal = "another reader".into();
    assert!(core.first(foreign).is_err());
    core.first(first).unwrap();
    core.unsubscribe_session(&[2]).unwrap();
}

#[test]
fn principal_arrays_preserve_present_and_absent_record_members() {
    use commonfabric_core_exec::Datum;
    use commonfabric_core_ir::plan::{TypeDef, TypeId};
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_store::schema::Value as Stored;
    let mut plan = fixture();
    let mut add_type = |ty| {
        let id = TypeId(plan.types.len() as u32);
        plan.types.push(ty);
        id
    };
    let principal = add_type(TypeDef::Principal);
    let optional = add_type(TypeDef::Optional { value: principal });
    let record = add_type(TypeDef::Record {
        fields: [(0, field(optional)), (1, field(optional))].into(),
    });
    let union = add_type(TypeDef::Union {
        cases: [(0, record)].into(),
    });
    let array = add_type(TypeDef::Array { element: union });
    plan.relations
        .get_mut(&REL)
        .unwrap()
        .fields
        .get_mut(&KEY)
        .unwrap()
        .ty = field(array);
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let datum = |v| Datum::new(v, public.clone());
    let author = datum(Value::Principal("author".into()));
    let value = datum(Value::Array(vec![datum(Value::Union {
        tag: 0,
        payload: datum(Value::Record(
            [
                (0, datum(Value::Some(author))),
                (1, datum(Value::Undefined)),
            ]
            .into(),
        )),
    })]));
    let mut entry = confirmed(1, 1);
    let encoded = encode_field(&plan, array, &value).unwrap();
    entry.row.fields.insert(KEY.0, encoded.clone());
    let world = materialize(
        &Default::default(),
        &plan,
        [entry],
        &mut labels,
        &Default::default(),
    )
    .unwrap();
    let decoded = &world.rows.values().next().unwrap().fields[&KEY];
    assert_eq!(decoded, &value);
    assert_eq!(encode_field(&plan, array, decoded).unwrap(), encoded);
    let Stored::Array(items) = encoded else {
        panic!("expected array")
    };
    let Some(Stored::Union(0, Some(payload))) = &items[0] else {
        panic!("expected union")
    };
    let Stored::Record(fields) = payload.as_ref() else {
        panic!("expected record")
    };
    assert!(matches!(fields[&0], Stored::Opaque(_)));
}
