//! Builds the instrumented VFS against the binding's bundled SQLite.

#![forbid(unsafe_code)]

fn main() {
    if std::env::var_os("CARGO_FEATURE_SERVER").is_some()
        && std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() != Ok("wasm32")
    {
        println!("cargo:rerun-if-changed=src/binding/probe.c");
        let mut build = cc::Build::new();
        build.define(
            "CF_TEST_IO",
            if std::env::var_os("CARGO_FEATURE_TEST_SUPPORT").is_some() {
                "1"
            } else {
                "0"
            },
        );
        if std::env::var_os("CARGO_FEATURE_MEASURE").is_some() {
            build.define("CF_MEASURE", None);
        }
        build
            .include(std::env::var_os("DEP_SQLITE3_INCLUDE").expect("bundled SQLite headers"))
            .file("src/binding/probe.c")
            .compile("cf_store_sqlite_probe");
    }
}
