//! Checks the exact sender requirement in the executable that the shell uses.

use commonfabric_core_ir::plan::{ExportName, decode_hashed_executable};

fn main() {
    let bytes = std::fs::read(std::env::args().nth(1).unwrap()).unwrap();
    let (plan, _) = decode_hashed_executable(&bytes).unwrap();
    let api = &plan.interface;
    let name = |n: &ExportName| String::from_utf16(&n.current.to_utf16()).unwrap();
    let offer = api
        .verbs
        .values()
        .find(|v| name(&v.name) == "offer")
        .unwrap();
    assert_eq!(api.sender_handlers.len(), 1);
    assert!(api.sender_handlers.contains(&offer.handler));
    assert!(!api.outputs.values().any(|v| name(&v.name) == "verbRoles"));
    println!("{}", offer.handler.0);
}
