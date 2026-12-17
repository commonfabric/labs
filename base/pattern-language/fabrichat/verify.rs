//! Verifies the bundle, then checks concrete providers regardless of link order.

use commonfabric_core_ir::plan::{PlanHash, ViewId, decode_executable};
use commonfabric_core_verify::{InstalledPlan, verify_plan_with_imports};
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
        assert_eq!(verify_plan_with_imports(&plan, &imports)?.hash(), expected);
        installed.push(InstalledPlan::install_with_imports(
            frame, expected, &imports,
        )?);
    }
    // An adapter can precede all its providers in the compiler manifest.
    let names = std::env::args().skip(1).collect::<Vec<_>>();
    let mut matched = std::collections::BTreeSet::new();
    for reader in &installed {
        let verified = reader.verified();
        for (&id, contract) in &verified.executable().interface.requires {
            for (other, name) in installed.iter().zip(&names) {
                let provider = other.verified();
                if !provider.executable().interface.provides.contains_key(&id) {
                    continue;
                }
                for q in contract.queries.keys() {
                    let view = verified
                        .member_view(id, ViewId(q.0), &provider)?
                        .ok_or("Missing member view")?;
                    assert!(provider.executable().views[&view].template.is_some());
                    eprintln!("{name} member_view {view:?}");
                    for v in contract.verbs.keys() {
                        let handler = verified.member_verb(id, *v, &provider)?;
                        eprintln!("{name} member_verb {handler:?}");
                        matched.insert(name.as_str());
                    }
                }
            }
        }
    }
    if let Some(root) = names.last() {
        let expected: &[&str] = match root.as_str() {
            "entry#Gallery" | "entry#Conversation" => {
                &["entry#LinkCard", "entry#Note", "entry#Poll"]
            }
            "entry#FabriChat" if names.iter().any(|n| n == "pieces.tsx#Note") => {
                &["pieces.tsx#LinkCard", "pieces.tsx#Note", "pieces.tsx#Poll"]
            }
            _ => &[],
        };
        assert_eq!(matched.into_iter().collect::<Vec<_>>(), expected);
    }
    println!("{}", installed.len());
    Ok(())
}
