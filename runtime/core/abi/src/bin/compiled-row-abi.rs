//! Native host for replaying a length-prefixed stream in one ABI instance.

#![forbid(unsafe_code)]

#[cfg(not(target_arch = "wasm32"))]
fn main() -> std::io::Result<()> {
    use std::io::{BufRead, BufReader, BufWriter, Error, ErrorKind, Read, Write, stdin, stdout};

    use commonfabric_core_abi::{Core, MAX_FRAME_BYTES, check_flows, run_operation};

    let mut core = Core::default();
    let mut input = BufReader::new(stdin().lock());
    let mut output = BufWriter::new(stdout().lock());
    let mut entries = 0u64;
    while !input.fill_buf()?.is_empty() {
        let mut header = [0; 5];
        input.read_exact(&mut header)?;
        let [opcode, a, b, c, d] = header;
        let size = u32::from_le_bytes([a, b, c, d]) as usize;
        if size > MAX_FRAME_BYTES {
            return Err(Error::new(
                ErrorKind::InvalidData,
                "native frame exceeds ABI limit",
            ));
        }
        let mut bytes = vec![0; size];
        input.read_exact(&mut bytes)?;
        entries += 1;
        let response = match opcode {
            0 => core.install(&bytes),
            1 => core.evaluate_batch(&bytes),
            2 => check_flows(&bytes),
            3 => run_operation(&bytes),
            4 if bytes.is_empty() => {
                core.reset();
                Vec::new()
            }
            _ => {
                return Err(Error::new(
                    ErrorKind::InvalidData,
                    "unknown native entry point",
                ));
            }
        };
        output.write_all(&(response.len() as u32).to_le_bytes())?;
        output.write_all(&response)?;
    }
    output.flush()?;
    eprintln!("ABI entries={entries}");
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
