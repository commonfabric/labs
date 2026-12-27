//! Build the probes against SQLite's pinned headers.

fn main() {
    println!("cargo:rerun-if-changed=src/native/probes.c");
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("wasm32") {
        cc::Build::new()
            .include(std::env::var_os("DEP_SQLITE3_INCLUDE").expect("SQLite header path"))
            .file("src/native/probes.c")
            .compile("floor_sqlite_probes");
    }
}
