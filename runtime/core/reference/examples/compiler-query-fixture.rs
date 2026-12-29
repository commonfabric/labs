//! Verifies compiler plans and runs query and handler fixtures for Deno tests.

use std::{collections::BTreeMap, io::Read as _};

use commonfabric_core_ir::{identity::SpaceIdentity, plan::*};
use commonfabric_core_kernel::{
    Atom, Clearance, IntegrityAtom, Label, LabelDictionary, MemoPosition, Recipient, TimedLabel,
    make_principal,
};
use commonfabric_core_reference::plan_exec::*;
use commonfabric_core_verify::{BootstrapLibraryOp, verify_plan};
use serde_json::{Value as Json, json};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input)?;
    let request: Json = serde_json::from_str(&input)?;
    let hex = request["plan"].as_str().unwrap();
    let bytes = (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16))
        .collect::<Result<Vec<_>, _>>()?;
    let plan = decode_executable(&bytes)?;
    verify_plan(&plan)?;

    let mut labels = LabelDictionary::new();
    if let Some(runs) = request["handlerRuns"].as_array() {
        println!(
            "{}",
            handler_runs(&plan, &request["rows"], runs, &mut labels)?
        );
        return Ok(());
    }
    let public = labels.public();
    let clearance = Clearance::new(&make_principal(0, &[]), &[], MemoPosition::default(), None);
    let identity = SpaceIdentity::new(&[1; 32]);
    let mut cursor = None;
    let mut results = Vec::new();
    for run in request["runs"].as_array().unwrap() {
        let query = QueryId(id(&run["query"]));
        let entry = FunctionId(id(&run["entry"]));
        let mut world = fixture_world(&plan, &run["rows"], &public);
        for (input, value) in run["inputs"].as_object().into_iter().flatten() {
            let input = InputId(input.parse()?);
            world
                .inputs
                .insert(input, datum(&plan, plan.inputs[&input].ty, value, &public));
        }
        let mut args = Vec::new();
        let mut caller = run["arguments"].as_array().into_iter().flatten();
        for param in &plan.queries[&query].parameters {
            if param.source == ParameterSource::Caller {
                args.push(datum(&plan, param.ty, caller.next().unwrap(), &public));
            } else {
                let value = &run["bound"][param.id.0.to_string()];
                world
                    .query_parameters
                    .insert((query, param.id), datum(&plan, param.ty, value, &public));
            }
        }
        assert!(caller.next().is_none(), "unused caller argument");
        if let Some(cursor) = cursor.take() {
            world.cursors.insert(Bytes(b"page".to_vec()), cursor);
        }
        let environment = Environment {
            delegate: None,
            origin: Default::default(),
            world: &world,
            clearance: &clearance,
            reader: None,
            library: &BTreeMap::new(),
            identity: &identity,
            ingress: 0,
        };
        let result = interpret(&plan, entry, args, &environment, &mut labels, 1_000_000)?;
        match result.result {
            Ok(value) => {
                if run["saveCursor"] == true {
                    let Value::Array(rows) = &*value.value else {
                        unreachable!()
                    };
                    cursor = Some(rows.last().unwrap().query_cursor().unwrap().clone());
                }
                results.push(json!({"value": output(&value)}));
            }
            Err(fault) => results.push(json!({"fault": format!("{:?}", fault.fault)})),
        }
    }
    println!("{}", Json::Array(results));
    Ok(())
}

include!("../../tests/compiler/handlers.rs");
fn operations(
    _: &ExecutablePlan,
) -> Result<BTreeMap<LibraryOpId, LibraryOp>, Box<dyn std::error::Error>> {
    Ok(BTreeMap::from([
        (
            LibraryOpId(BootstrapLibraryOp::NumberIsFinite as u32),
            LibraryOp::Numeric("isFinite"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::NumberIsInteger as u32),
            LibraryOp::Numeric("isInteger"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::RegExpReplace as u32),
            LibraryOp::RegExp("replace"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::NumberIsSafeInteger as u32),
            LibraryOp::Numeric("isSafeInteger"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::MathMax as u32),
            LibraryOp::Numeric("max"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::StringConcat as u32),
            LibraryOp::String("concat"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::NumberIsNaN as u32),
            LibraryOp::Numeric("isNaN"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::MathTrunc as u32),
            LibraryOp::Numeric("trunc"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::StringLess as u32),
            LibraryOp::String("less"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::StringGreater as u32),
            LibraryOp::String("greater"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::MathFloor as u32),
            LibraryOp::Numeric("floor"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::StringTrim as u32),
            LibraryOp::String("trim"),
        ),
        (
            LibraryOpId(BootstrapLibraryOp::RegExpTest as u32),
            LibraryOp::RegExp("test"),
        ),
    ]))
}
fn apply(run: &Run, world: &mut World) {
    run.apply_rows(world);
}
