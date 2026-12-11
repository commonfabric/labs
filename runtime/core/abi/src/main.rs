//! Runs one canonical byte frame from stdin.

use std::io::{self, Read, Write};

use commonfabric_core_abi::{
    MAX_FLOW_REQUEST_BYTES, MAX_OPERATION_REQUEST_BYTES, check_flows, run_operation,
};

type Operation = fn(&[u8]) -> Vec<u8>;

fn main() -> io::Result<()> {
    let mut args = std::env::args_os().skip(1);
    let (limit, operation): (usize, Operation) = match args.next().as_deref() {
        None => (MAX_FLOW_REQUEST_BYTES, check_flows),
        Some(flag) if flag == "--operation" && args.next().is_none() => {
            (MAX_OPERATION_REQUEST_BYTES, run_operation)
        }
        _ => {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Use --operation for a local value operation",
            ));
        }
    };
    let mut bytes = Vec::new();
    // Distinguish a maximal delimited frame from oversized input.
    io::stdin()
        .lock()
        .take((limit + 2) as u64)
        .read_to_end(&mut bytes)?;
    if bytes.last() == Some(&b'\n') {
        bytes.pop();
    }
    let mut output = io::stdout().lock();
    output.write_all(&operation(&bytes))?;
    output.write_all(b"\n")?;
    output.flush()
}
