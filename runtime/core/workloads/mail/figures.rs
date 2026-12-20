//! Measures a mirrored mail store on a row server, one figure per target.
#[cfg(not(target_arch = "wasm32"))]
mod driver;

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if let Err(error) = driver::main() {
        eprintln!("{error}");
        std::process::exit(1);
    }
}
