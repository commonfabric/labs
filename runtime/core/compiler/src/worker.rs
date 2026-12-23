//! Runs one framed compile after entering the child sandbox.

use commonfabric_core_compiler::{
    CompileRequest, compile_in_process,
    isolated::{Failure, read_frame, write_frame},
};

/// Enters confinement before accepting any source bytes.
pub fn run(limit: usize, cpu_seconds: Option<u32>, types_only: bool) -> Result<(), Failure> {
    crate::confinement::enter(limit, cpu_seconds);
    let input = read_frame(std::io::stdin().lock())?;
    let request = CompileRequest::decode(&input)?;
    drop(input);
    let response = if types_only {
        commonfabric_core_compiler::check_types(&request)
    } else {
        compile_in_process(&request)
    };
    write_frame(std::io::stdout().lock(), &response.encode()?)
}
