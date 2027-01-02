//! Prints what the presses of pattern tests show before the server answers:
//! one line of JSON for each press, and then a table. The arguments are test
//! files. From the root of the repository:
//!
//! ```sh
//! cargo run --manifest-path runtime/core/Cargo.toml \
//!   -p commonfabric-core-workloads --example paired-run -- FILE...
//! ```

#[cfg(not(target_arch = "wasm32"))]
#[path = "../tests/paired-run/compare.rs"]
mod compare;
#[cfg(not(target_arch = "wasm32"))]
#[path = "../tests/paired-run/page.rs"]
mod page;
#[cfg(not(target_arch = "wasm32"))]
#[path = "../tests/paired-run/repeat.rs"]
mod repeat;
#[cfg(not(target_arch = "wasm32"))]
#[path = "../../server/tests/support/review.rs"]
mod review;

#[cfg(not(target_arch = "wasm32"))]
fn main() -> Result<(), String> {
    let files: Vec<_> = std::env::args_os().skip(1).map(Into::into).collect();
    let workers = std::thread::available_parallelism().map_or(4, |n| n.get());
    let records = repeat::repeat(&files, workers)?;
    for record in &records {
        println!("{}", serde_json::to_string(record).expect("a line"));
    }
    eprint!("{}", repeat::table(&records));
    Ok(())
}

#[cfg(target_arch = "wasm32")]
fn main() {}
