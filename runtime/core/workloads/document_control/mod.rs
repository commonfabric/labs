//! Encoded entity layout used by every document arm.

use crate::tables::*;
use commonfabric_core_ir::plan::*;

pub fn layout(source: &ExecutablePlan) -> ExecutablePlan {
    let mut b = builder(64);
    for (&id, def) in &source.relations {
        if def.scope == Scope::PerSpace {
            table(
                &mut b,
                id.0,
                &format!("document{}", id.0),
                Scope::PerSpace,
                &[("payload", TypeDef::Bytes)],
                &[],
            );
        }
    }
    b.plan.header.lineage = source.header.lineage;
    b.finish()
}
