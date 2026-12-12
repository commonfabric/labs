//! Runs a single bounded compilation on standard input and output.

#[cfg(not(target_arch = "wasm32"))]
mod confinement;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), commonfabric_core_compiler::isolated::Failure> {
    use commonfabric_core_compiler::{
        CompileRequest, compile_in_process,
        isolated::{read_frame, write_frame},
    };
    if std::env::args().nth(1).as_deref() == Some("--print-table") {
        println!(
            "{}",
            serde_json::to_string(&commonfabric_core_compiler::table::language())
                .expect("static language table")
        );
        return Ok(());
    }
    let limit = std::env::args()
        .nth(1)
        .map_or(256 << 20, |s| s.parse().unwrap_or(0));
    confinement::enter(limit);
    let input = read_frame(std::io::stdin().lock())?;
    let request = CompileRequest::decode(&input)?;
    drop(input);
    let response = if std::env::args().nth(2).as_deref() == Some("--check-types") {
        commonfabric_core_compiler::check_types(&request)
    } else {
        compile_in_process(&request)
    };
    write_frame(std::io::stdout().lock(), &response.encode()?)
}

#[cfg(target_arch = "wasm32")]
fn main() {}
