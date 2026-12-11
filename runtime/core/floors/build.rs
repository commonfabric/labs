//! Build the SQLite VFS probes against the pinned amalgamation's headers.

fn main() {
    if std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("wasm32") {
        println!("cargo:rerun-if-changed=src/native/probes.c");
        cc::Build::new()
            .include(std::env::var_os("DEP_SQLITE3_INCLUDE").expect("SQLite header path"))
            .file("src/native/probes.c")
            .compile("floor_sqlite_probes");
    }
}
