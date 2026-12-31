#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_exec::roles::{Role, SpaceRoles, Subject, role};
use commonfabric_core_store::{binding::Store, events::PrincipalId};

#[test]
fn role_reads_both_entries_on_each_use_and_requires_a_live_entry() {
    let dir = std::env::temp_dir().join(format!("core-roles-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut store = Store::open(dir.join("space")).unwrap();
    let founder = PrincipalId([1; 32]);
    let actor = PrincipalId([2; 32]);
    let other = PrincipalId([3; 32]);
    let space = SpaceRoles::new(store.members());
    assert_eq!(role(actor, &space), None);
    assert_eq!(role(other, &space), None);
    store
        .set_member(Subject::Principal(founder), Some(Role::Owner))
        .unwrap();
    assert_eq!(role(actor, &space), None);
    assert_eq!(role(other, &space), None);
    let roles = [
        None,
        Some(Role::Sender),
        Some(Role::Reader),
        Some(Role::Writer),
        Some(Role::Owner),
    ];
    for own in roles {
        store.set_member(Subject::Principal(actor), own).unwrap();
        for &everyone in &roles[..4] {
            store.set_member(Subject::Everyone, everyone).unwrap();
            assert_eq!(role(actor, &space), own.max(everyone));
            assert_eq!(role(other, &space), everyone);
            assert_eq!(role(founder, &space), Some(Role::Owner));
        }
    }
    store.set_member(Subject::Principal(actor), None).unwrap();
    assert_eq!(role(actor, &space), Some(Role::Writer));
    store.set_member(Subject::Everyone, None).unwrap();
    assert_eq!(role(actor, &space), None);
    drop(store);
    assert_eq!(role(founder, &space), None);
    assert_eq!(role(actor, &space), None);
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn member_projection_rechecks_row_and_field_labels_after_demotion_and_revocation() {
    use commonfabric_core_exec::runtime::MemberSnapshot;
    use commonfabric_core_identity::MlDsa65Did;
    use commonfabric_core_kernel::{
        Atom, Clearance, LabelDictionary, MemoPosition, make_principal,
    };

    let dir = std::env::temp_dir().join(format!("core-member-labels-{}", std::process::id()));
    std::fs::create_dir(&dir).unwrap();
    let mut store = Store::open(dir.join("space")).unwrap();
    let did = |id: PrincipalId| MlDsa65Did::from_digest(id.0).to_string();
    let owner = PrincipalId([1; 32]);
    let member = PrincipalId([2; 32]);
    store
        .set_member(Subject::Principal(owner), Some(Role::Owner))
        .unwrap();
    let mut labels = LabelDictionary::new();
    let clearance = Clearance::new(
        &make_principal(0, &[Atom::User(did(member))]),
        &[],
        MemoPosition::default(),
        None,
    );
    for (role, readable) in [
        (Role::Owner, true),
        (Role::Reader, true),
        (Role::Sender, false),
        (Role::Writer, true),
    ] {
        store
            .set_member(Subject::Principal(member), Some(role))
            .unwrap();
        let projection = MemberSnapshot::project(&store, &did(owner), &mut labels).unwrap();
        assert_eq!(projection.rows.len(), 2);
        assert_eq!(
            MemberSnapshot::project(&store, &did(member), &mut labels).is_ok(),
            readable
        );
        for (_, row) in projection.rows.iter() {
            assert_eq!(
                labels.can_access_id(&clearance, &row.label).unwrap(),
                readable
            );
            let commonfabric_core_exec::Value::Record(fields) = &*row.value else {
                panic!()
            };
            for field in fields.values() {
                assert_eq!(
                    labels.can_access_id(&clearance, &field.label).unwrap(),
                    readable
                );
            }
        }
    }
    store.set_member(Subject::Principal(member), None).unwrap();
    assert!(MemberSnapshot::project(&store, &did(member), &mut labels).is_err());
    let projection = MemberSnapshot::project(&store, &did(owner), &mut labels).unwrap();
    assert_eq!(projection.rows.len(), 1);
    assert!(!labels.can_access_id(&clearance, &projection.label).unwrap());
    drop(store);
    std::fs::remove_dir_all(dir).unwrap();
}

/// A reader that asks for one page after the other must miss no member that
/// stays (READ-21), so a change of a role moves no row.
#[test]
fn members_keep_their_places_when_a_role_changes() {
    use commonfabric_core_exec::runtime::{MemberSnapshot, MemberSubject, SpaceMember};
    use commonfabric_core_kernel::LabelDictionary;

    let member = |subject: Option<u8>, role| SpaceMember {
        id: commonfabric_core_ir::identity::Id::from_bytes([subject.unwrap_or(9); 32]),
        subject: subject.map_or(MemberSubject::Everyone, |n| {
            MemberSubject::Principal([n; 32])
        }),
        role,
    };
    let labels = LabelDictionary::new();
    let order = |entries: &[SpaceMember]| {
        let snapshot = MemberSnapshot::new(entries, labels.public());
        let rows = snapshot.rows.iter();
        rows.map(|(id, _)| id.as_bytes()[0]).collect::<Vec<_>>()
    };
    let everyone = member(None, Role::Reader);
    let before = [
        everyone.clone(),
        member(Some(3), Role::Owner),
        member(Some(1), Role::Reader),
        member(Some(2), Role::Writer),
    ];
    // The store lists the entry that changed last at the end.
    let after = [
        everyone,
        member(Some(3), Role::Owner),
        member(Some(2), Role::Writer),
        member(Some(1), Role::Writer),
    ];
    assert_eq!(order(&before), [1, 2, 3, 9]);
    assert_eq!(order(&after), order(&before));
}

#[path = "support/compiler.rs"]
mod compiler;

#[test]
fn only_a_plan_with_a_group_column_gets_group_entries() {
    use commonfabric_core_exec::{
        Value, World,
        client::{BrowserPolicy, BrowserSession},
        eval::Evaluator,
        runtime::SpaceMember,
    };
    use commonfabric_core_ir::{
        identity::SpaceIdentity,
        plan::{Operator, decode_executable},
    };
    use commonfabric_core_kernel::LabelDictionary;
    use commonfabric_core_store::members::{Group, Member, MemberEntry};

    // The fixture exports `people: members().map(m => m.role)` with the
    // two-column record. Its plan bytes exercise the reader and verifier.
    let two = include_bytes!("fixtures/two-column-members.bin");
    let three = compiler::compile(
        r#"
import {members,pattern,type PatternState} from "@commonfabric/pattern-language";
export const Page = pattern((_s:PatternState<{}>)=>({
    people: members().map(m=>m.group === undefined ? m.role : m.group)
}));
"#,
    );
    let entry = |n, subject| {
        SpaceMember::from(MemberEntry {
            id: [n; 16],
            member: Member {
                subject,
                role: Role::Reader,
                changed_at: n.into(),
            },
        })
    };
    let subject = Subject::Group(Group::Members {
        space: [7; 32],
        at_least: Role::Reader,
    });
    let mut roles = commonfabric_core_exec::space_instance::PublishedRoles::default();
    roles.update(subject, Some(Role::Owner));
    assert_eq!(roles.role(PrincipalId([7; 32])), None);
    let group = entry(1, subject);
    let person = entry(2, Subject::Principal(PrincipalId([3; 32])));
    let everyone = entry(3, Subject::Everyone);
    let mut labels = LabelDictionary::new();
    let (session, _) = BrowserPolicy {
        viewer_role: Some(Role::Reader),
        space_members: vec![everyone.clone(), group.clone(), person.clone()],
        ..Default::default()
    }
    .session(
        &BrowserSession {
            principal: "Dan".into(),
            id: vec![],
        },
        0,
        &labels,
    )
    .unwrap();
    for (bytes, groups) in [(two.as_slice(), false), (three.plan_bytes.as_slice(), true)] {
        let plan = decode_executable(bytes).unwrap();
        let verified = commonfabric_core_verify::verify_plan(&plan).unwrap();
        let (world, identity) = (World::default(), SpaceIdentity::new(&[8; 32]));
        let (bindings, authority) = Default::default();
        let evaluator = Evaluator::new(
            &verified, &world, &session, &identity, &bindings, &authority,
        );
        let (&query, def) = plan.queries.first_key_value().unwrap();
        let rows = evaluator
            .query(query, &[], &mut labels, 100_000, &mut Default::default())
            .unwrap()
            .rows;
        let mut ids = vec![person.id, everyone.id];
        if groups {
            ids.insert(0, group.id);
        }
        assert_eq!(rows.iter().map(|r| r.id).collect::<Vec<_>>(), ids);
        let Operator::ApplyWithArguments { function, .. } = def.nodes[0].operator else {
            panic!()
        };
        let value = evaluator
            .function(function, vec![], &mut labels, 100_000)
            .unwrap()
            .result
            .unwrap();
        let Value::Array(entries) = &*value.value else {
            panic!()
        };
        assert_eq!(entries.len(), ids.len());
        let offset = usize::from(groups);
        let Value::Record(person) = &*entries[offset].value else {
            panic!()
        };
        let Value::Record(public) = &*entries[offset + 1].value else {
            panic!()
        };
        assert!(matches!(
            &*person[&(offset as u32 + 1)].value,
            Value::Principal(_)
        ));
        assert!(matches!(&*public[&(offset as u32)].value, Value::Enum(1)));
        assert_eq!(public.len(), 1);
        if groups {
            let Value::Record(fields) = &*entries[0].value else {
                panic!()
            };
            assert!(matches!(&*fields[&0].value, Value::Text(_)));
            assert!(!fields.contains_key(&2));
        }
    }
}
