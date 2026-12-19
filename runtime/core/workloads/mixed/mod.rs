//! Readers depend on the exported minimum, independently of member code.

use crate::tables::*;
use commonfabric_core_ir::plan::{ExecutablePlan, Scope::*, TypeDef::*};

fn collection(lineage: u8, name: &str) -> ExecutablePlan {
    let mut b = builder(lineage);
    table(
        &mut b,
        0,
        name,
        PerSpace,
        &[
            ("title", String),
            ("status", Bool),
            ("order", Int),
            ("text", String),
        ],
        &[],
    );
    insert(&mut b, 0, "add");
    if lineage != 63 {
        window(
            &mut b,
            1,
            1,
            if lineage == 62 { 0 } else { 2 },
            lineage == 61,
        );
    }
    b.finish()
}

pub fn list() -> ExecutablePlan {
    collection(61, "messages")
}
pub fn board() -> ExecutablePlan {
    collection(62, "topics")
}
pub fn member(n: u32) -> ExecutablePlan {
    let mut plan = collection(63, "minimum");
    plan.header.lineage.0[..4].copy_from_slice(&n.to_be_bytes());
    plan
}
