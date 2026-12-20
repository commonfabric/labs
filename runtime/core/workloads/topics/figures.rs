//! Release measurements for one file-backed space, emitted as JSONL.

#[cfg(not(target_arch = "wasm32"))]
#[path = "measure.rs"]
mod measure;

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|argument| argument == "--measure") {
        if cfg!(debug_assertions) {
            eprintln!("Run the figures target with --release");
            std::process::exit(2);
        }
        measure::run();
    }
}
