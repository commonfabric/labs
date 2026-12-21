//! Handler writes freeze the selected contents. Later projections keep the
//! identity of the field that supplied their receiver.

use super::*;
use std::collections::BTreeSet;

fn with_state(fields: &str, body: &str) -> Report {
    let mut req = request(body);
    let source = req.modules.get_mut("main.tsx").unwrap();
    *source = source.replace("type State={", &format!("type State={{{fields}"));
    explain_flows(&req).unwrap().remove(0).body.unwrap()
}

fn value_reads(report: &Report, write: usize) -> BTreeSet<&str> {
    report.writes[write].paths[0]
        .value
        .iter()
        .filter_map(|&i| match &report.reads[i].input {
            Input::State(name) => Some(name.as_str()),
            _ => None,
        })
        .collect()
}

#[test]
fn replacing_a_state_array_separates_old_local_and_staged_contents() {
    let r = with_state(
        "items:number[];",
        "const old=s.items;
         old.push(s.secret);
         const next:number[]=[s.visible];
         s.items=next;
         next.push(s.variable);
         s.items.push(1);
         s.visible=old.length;
         s.visible=s.items.length;",
    );
    assert_eq!(r.writes.len(), 5);
    let [old, local, staged] = &r.mutations[..] else {
        panic!("expected three mutations, got {:?}", r.mutations);
    };
    assert!(old.escapes && staged.escapes && !local.escapes);
    assert_ne!(old.affected, staged.affected);
    assert_ne!(local.affected, staged.affected);
    assert_eq!(r.writes[2].field, "items");
    assert!(r.writes[2].indirect);
    assert_eq!(value_reads(&r, 3), ["items", "secret"].into());
    assert_eq!(value_reads(&r, 4), ["visible", "items"].into());
}

#[test]
fn a_state_record_copies_nested_values_and_keeps_sibling_reads_separate() {
    let r = with_state(
        "box:{left:number[];right:number[]};",
        "const xs:number[]=[s.visible];
         s.box={left:xs,right:[s.secret]};
         xs.push(s.variable);
         const copy=s.box.left;
         copy.push(1);
         s.visible=s.box.left.length;
         s.visible=s.box.right.length;",
    );
    assert_eq!(r.writes.len(), 4);
    assert!(!r.mutations[0].escapes);
    assert!(r.mutations[1].escapes);
    assert_eq!(r.writes[1].field, "box");
    assert_eq!(value_reads(&r, 2), ["visible", "box"].into());
    assert_eq!(value_reads(&r, 3), ["secret", "box"].into());
}

#[test]
fn a_local_record_can_carry_an_alias_of_an_external_receiver() {
    let r = with_state(
        "items:number[];other:number[];",
        "const box={xs:s.items,ys:s.other}; box.xs.push(1); box.ys.push(2);",
    );
    assert_eq!(r.writes.len(), 2);
    assert_eq!(r.writes[0].field, "items");
    assert_eq!(r.writes[1].field, "other");
    assert!(r.writes.iter().all(|w| w.indirect && w.runtime_ceiling));
}

#[test]
fn a_nested_receiver_preserves_the_field_selected_on_each_path() {
    let r = with_state(
        "a:number[][];b:number[][];",
        "const groups=s.gate?s.a:s.b;
         const found=groups.at(s.visible);
         if(found!==undefined){const items=found; items.push(s.secret);}",
    );
    assert_eq!(r.writes.len(), 2);
    assert_eq!(r.writes[0].at, r.writes[1].at);
    for (w, field) in r.writes.iter().zip(["a", "b"]) {
        assert_eq!(w.field, field);
        assert!(w.indirect && w.runtime_ceiling);
        assert_eq!(w.paths.len(), 1);
        let path = &w.paths[0];
        for name in ["gate", field, "visible"] {
            assert!(
                path.destination
                    .iter()
                    .any(|&i| matches!(&r.reads[i].input, Input::State(n) if n == name))
            );
        }
    }
}
