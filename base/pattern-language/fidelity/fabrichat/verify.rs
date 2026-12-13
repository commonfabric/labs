//! Verifies each dependency before using it to check the importing plan.

use commonfabric_core_ir::plan::{PlanHash, ViewId, decode_executable};
use commonfabric_core_verify::{InstalledPlan, verify_plan, verify_plan_with_imports};
use std::io::{self, BufRead};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut installed = Vec::new();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let bytes = (0..line.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&line[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()?;
        let (hash, frame) = bytes.split_at_checked(32).ok_or("Missing plan hash")?;
        let expected = PlanHash(hash.try_into()?);
        let plan = decode_executable(frame)?;
        let imports = installed.iter().collect::<Vec<_>>();
        let verified = if plan.sub_plans.is_empty() {
            verify_plan(&plan)?
        } else {
            verify_plan_with_imports(&plan, &imports)?
        };
        assert_eq!(verified.hash(), expected);
        // Installation alone does not check invocation against a concrete provider.
        for (&id, contract) in &plan.interface.requires {
            for other in &installed {
                let provider = other.verified();
                if !provider.executable().interface.provides.contains_key(&id) {
                    continue;
                }
                for q in contract.queries.keys() {
                    eprintln!(
                        "Provider {:02x?} MemberView {:?}",
                        &provider.hash().0[..4],
                        verified.member_view(id, ViewId(q.0), &provider)
                    );
                }
                for v in contract.verbs.keys() {
                    eprintln!(
                        "Member verb {:?} {:?}",
                        v,
                        verified.member_verb(id, *v, &provider)
                    );
                }
            }
        }
        installed.push(InstalledPlan::install_with_imports(
            frame, expected, &imports,
        )?);
    }
    println!("{}", installed.len());
    Ok(())
}
