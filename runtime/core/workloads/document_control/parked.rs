//! Expensive history fixture, opt in like the Topics figures.

#[cfg(not(target_arch = "wasm32"))]
#[allow(dead_code)]
mod harness;

fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    if std::env::args().any(|arg| arg == "--measure") {
        if cfg!(debug_assertions) {
            panic!("Use --release");
        }
        harness::parked::run();
    }
}
