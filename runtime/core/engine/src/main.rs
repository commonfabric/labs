//! Reads one evaluation request per line from a trusted host.

use std::io::{self, BufRead, Write};

fn main() -> io::Result<()> {
    let mut output = io::stdout().lock();
    for input in io::stdin().lock().split(b'\n') {
        let result = commonfabric_core_engine::evaluate_json(&input?);
        output.write_all(&result)?;
        output.write_all(b"\n")?;
        output.flush()?;
    }
    Ok(())
}
