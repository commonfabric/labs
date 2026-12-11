//! Runs one canonical flow-check frame from stdin.

use std::io::{self, Read, Write};

use commonfabric_core_abi::{MAX_FLOW_REQUEST_BYTES, check_flows};

fn main() -> io::Result<()> {
    let mut bytes = Vec::new();
    // The extra bytes distinguish a maximal frame with a line delimiter
    // from oversized input without reading the whole stream into memory.
    io::stdin()
        .lock()
        .take((MAX_FLOW_REQUEST_BYTES + 2) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    let mut output = io::stdout().lock();
    output.write_all(&check_flows(&bytes))?;
    output.write_all(b"\n")?;
    output.flush()
}
