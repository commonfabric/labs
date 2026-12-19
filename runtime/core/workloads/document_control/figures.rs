//! Runs both arms in alternating order in one process.
#[cfg(not(target_arch = "wasm32"))]
mod harness;
fn main() {
    #[cfg(not(target_arch = "wasm32"))]
    {
        let mut args = std::env::args().skip(1);
        let name = args.next().expect("Supply a workload");
        let smoke = args.next().is_some_and(|arg| arg == "--smoke");
        assert!(
            smoke || !cfg!(debug_assertions),
            "Use --release for figures"
        );
        harness::run(&name, if smoke { 2 } else { 300 });
    }
}
