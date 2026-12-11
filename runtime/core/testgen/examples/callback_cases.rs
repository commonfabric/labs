//! Writes canonical ABI requests and independent expectations as JSON lines.

use commonfabric_core_ir::function::{Program, codec};
use commonfabric_core_testgen::{Fault, SEEDS, generate};
use serde_json::{Value, json};

fn integer(value: i64) -> Value {
    json!({"kind": "int", "value": value.to_string()})
}

fn emit(seed: u64, fault: Option<Fault>, plan: &Program, inputs: [i64; 3], expected: [i64; 3]) {
    let bytes = codec::encode(plan).unwrap();
    let units: Vec<u16> = bytes
        .into_iter()
        .flat_map(|byte| [byte >> 4, byte & 15])
        .map(|digit| char::from_digit(u32::from(digit), 16).unwrap() as u16)
        .collect();
    // The ABI requires this exact top-level member order.
    let arguments = json!([
        {"kind": "array", "value": inputs.map(integer)},
        {"kind": "utf16", "value": units},
        integer(0)
    ]);
    let request = format!(
        r#"{{"version":1,"family":"callback","operation":"map","inputs":{arguments},"fuel":100000}}"#
    );
    let output = fault
        .is_none()
        .then(|| json!({"kind": "array", "value": expected.map(integer)}));
    println!(
        "{}",
        json!({
            "seed": seed,
            "fault": fault.map(|fault| format!("{fault:?}")),
            "request": request,
            "output": output
        })
    );
}

fn main() {
    for seed in SEEDS {
        let case = generate(seed);
        emit(seed, None, &case.program, case.inputs, case.expected);
        for fault in Fault::ALL {
            emit(
                seed,
                Some(fault),
                &case.mutate(fault),
                case.inputs,
                case.expected,
            );
        }
    }
}
