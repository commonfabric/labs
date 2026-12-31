//! Exercises the compiler's actual activity graph at the browser composition limit.

#![cfg(not(target_arch = "wasm32"))]

use commonfabric_core_exec::cfc::Session;
use commonfabric_core_exec::eval::{EvalCounters, Evaluator};
use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{Clearance, LabelDictionary, MemoPosition, make_principal};
use commonfabric_core_reference::plan_exec as reference;
use commonfabric_core_verify::{BootstrapLibraryOp, verify_plan};
use std::{collections::BTreeMap, process::Command};

#[test]
fn compiled_topics_activity_at_browser_budget() {
    let compiled = Command::new("deno")
        .current_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/../../.."))
        .args([
            "run",
            "--allow-read",
            "--allow-env=CARGO_TARGET_DIR,TSC_*,NODE_INSPECTOR_IPC,VSCODE_INSPECTOR_OPTIONS,NODE_ENV",
            "base/pattern-language/test/harness/topics-scale.ts",
        ])
        .output()
        .unwrap();
    assert!(
        compiled.status.success(),
        "{}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let fixtures: Vec<serde_json::Value> = serde_json::from_slice(&compiled.stdout).unwrap();
    assert_eq!(fixtures.len(), 3);
    for fixture in fixtures {
        exercise(&fixture);
    }
}

fn exercise(fixture: &serde_json::Value) {
    const BUDGET: u64 = 1_048_576;
    let scenario = fixture["scenario"].as_str().unwrap();
    let count = match scenario {
        "activity" => 4000,
        "page" | "all" => 5000,
        _ => panic!("unknown query"),
    };
    let hex = fixture["plan"].as_str().unwrap();
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap())
        .collect::<Vec<_>>();
    let plan = decode_executable(&bytes).unwrap();
    let verified = verify_plan(&plan).unwrap();
    let query = QueryId(fixture["query"].as_u64().unwrap() as u32);
    let relation = RelationId(fixture["relation"].as_u64().unwrap() as u32);
    let field = |name: &str| FieldId(fixture["fields"][name].as_u64().unwrap() as u32);
    let mut labels = LabelDictionary::new();
    let public = labels.public();
    let clearance = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None);
    let identity = SpaceIdentity::new(&[1; 32]);
    // The two interpreters have separate value types and snapshot owners.
    macro_rules! snapshot {
        () => {{
            let mut world = World::default();
            let datum = |value| Datum::new(value, public.clone());
            let number = |n: u32| datum(Value::Number(Number::new(n as f64)));
            let text = |s: &str| datum(Value::Text(Text::from(s)));
            for (&id, def) in &plan.relations {
                world.existence.insert(id, public.clone());
                for &field in def.fields.keys() {
                    world.field_labels.insert((id, field), public.clone());
                }
            }
            for param in &plan.queries[&query].parameters {
                let value = match &plan.types[param.ty.0 as usize] {
                    TypeDef::Enum { cases } => datum(Value::Enum(
                        *cases
                            .iter()
                            .find(|(_, v)| **v == Text::from("activity"))
                            .unwrap()
                            .0,
                    )),
                    TypeDef::String => text(""),
                    TypeDef::Number => number(50),
                    _ => panic!("unexpected parameter"),
                };
                world.query_parameters.insert((query, param.id), value);
            }
            let author = datum(Value::Union {
                tag: 0,
                payload: datum(Value::Record(BTreeMap::from([
                    (0, text("agent")),
                    (1, text("Alice")),
                    (2, datum(Value::Principal(Text::from("alice")))),
                ]))),
            });
            for i in 1..=count {
                let id = format!("cfrow1:{i:064x}").parse().unwrap();
                let mut fields = BTreeMap::from([(field("title"), text(&format!("Topic {i}")))]);
                if scenario == "activity" {
                    fields.extend([
                        (field("number"), number(i)),
                        (field("body"), text("")),
                        (
                            field("filed"),
                            datum(Value::Record(BTreeMap::from([
                                (0, number(i)),
                                (1, author.clone()),
                            ]))),
                        ),
                    ]);
                }
                world.rows.insert(
                    RowKey { relation, id },
                    Row {
                        fields,
                        existence: public.clone(),
                    },
                );
            }
            world
        }};
    }
    macro_rules! check {
        ($rows:expr) => {{
            let rows = $rows;
            assert_eq!(rows.len(), if scenario == "all" { 5000 } else { 50 });
            for (offset, row) in rows.iter().enumerate() {
                let Value::Record(card) = &*row.value else {
                    panic!("missing card")
                };
                if scenario != "activity" {
                    let projected = if scenario == "all" {
                        // The named record output encloses the mapped value.
                        assert_eq!(card.len(), 1);
                        let Value::Record(fields) = &*card.values().next().unwrap().value else {
                            panic!("missing mapped record")
                        };
                        fields
                    } else {
                        card
                    };
                    assert_eq!(
                        *projected[&0].value,
                        Value::Text(Text::from(format!("Topic {}", offset + 1).as_str()))
                    );
                    continue;
                }
                let i = 4000 - offset;
                assert_eq!(
                    *card[&2].value,
                    Value::Text(Text::from(format!("Topic {i}").as_str()))
                );
                assert_eq!(*card[&1].value, Value::Number(Number::new(i as f64)));
                assert_eq!(
                    *card[&3].value,
                    Value::Reference(Reference::Row(RowKey {
                        relation,
                        id: format!("cfrow1:{i:064x}").parse().unwrap()
                    }))
                );
            }
        }};
    }
    {
        use commonfabric_core_exec::{Datum, Reference, Row, RowKey, Value, World};
        let world = snapshot!();
        let session = Session::authenticated(
            Text::from("alice"),
            public.clone(),
            clearance.clone(),
            vec![],
            vec![],
            0,
        );
        let mut counts = EvalCounters::default();
        let result = Evaluator::new(
            &verified,
            &world,
            &session,
            &identity,
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
        .query(query, &[], &mut labels, BUDGET, &mut counts);
        eprintln!("{scenario} exec fuel {}", counts.fuel_used);
        assert!(counts.fuel_used < BUDGET);
        // The row evaluator returns a projection that clients can page.
        assert_eq!(counts.rows_scanned, u64::from(count));
        check!(
            result
                .unwrap()
                .rows
                .into_iter()
                .map(|row| row.record)
                .collect::<Vec<_>>()
        );
    }
    {
        use reference::{Datum, LibraryOp, Reference, Row, RowKey, Value, World};
        let world = snapshot!();
        let library = BTreeMap::from([
            (
                LibraryOpId(BootstrapLibraryOp::MathMax as u32),
                LibraryOp::Numeric("max"),
            ),
            (
                LibraryOpId(BootstrapLibraryOp::StringTrim as u32),
                LibraryOp::String("trim"),
            ),
            (
                LibraryOpId(BootstrapLibraryOp::StringLess as u32),
                LibraryOp::String("less"),
            ),
            (
                LibraryOpId(BootstrapLibraryOp::StringGreater as u32),
                LibraryOp::String("greater"),
            ),
        ]);
        let env = reference::Environment {
            delegate: None,
            origin: Default::default(),
            world: &world,
            clearance: &clearance,
            reader: None,
            library: &library,
            identity: &identity,
            ingress: 0,
        };
        let run =
            reference::interpret_query(&plan, query, vec![], &env, &mut labels, BUDGET).unwrap();
        eprintln!("{scenario} reference fuel {}", run.fuel_used);
        assert!(run.fuel_used < BUDGET);
        // The reference invocation materializes the entire result as one array.
        if scenario == "all" {
            assert!(matches!(
                run.result.unwrap_err().fault,
                reference::RunFault::ResourceLimit
            ));
            return;
        }
        let result = run.result.unwrap();
        let Value::Array(rows) = &*result.value else {
            panic!("missing activity")
        };
        check!(rows);
    }
}
