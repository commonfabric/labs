//! Installs the compiler's dependency-ordered frames against their advertised hashes.

use commonfabric_core_ir::plan::PlanHash;
use commonfabric_core_verify::InstalledPlan;
use std::io::{self, BufRead};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut installed = Vec::new();
    for line in io::stdin().lock().lines() {
        let line = line?;
        let bytes = (0..line.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&line[i..i + 2], 16))
            .collect::<Result<Vec<_>, _>>()?;
        let hash = PlanHash(bytes[..32].try_into()?);
        let imports = installed.iter().collect::<Vec<_>>();
        installed.push(InstalledPlan::install_with_imports(
            &bytes[32..],
            hash,
            &imports,
        )?);
    }
    println!("{}", installed.len());
    Ok(())
}
