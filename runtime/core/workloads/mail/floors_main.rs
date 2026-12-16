//! Runs the floor experiments for a mirrored mail store at its design size.
#[cfg(not(target_arch = "wasm32"))]
mod floors;

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(error) = floors::main() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
