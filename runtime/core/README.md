# Compiled row runtime workspace

Run the Rust lane commands from this directory. Rustup reads the exact compiler
version, target, and components from `rust-toolchain.toml`.

```sh
python3 check-test-catalog.py
cargo fmt --all --check
cargo clippy --workspace --all-targets --locked -- -D warnings
cargo clippy --locked --package commonfabric-core-wasm --target wasm32-unknown-unknown --all-targets -- -D warnings
cargo build --workspace --locked
cargo test --workspace --locked
cargo test --locked --package commonfabric-core-wasm --target wasm32-unknown-unknown --lib
cargo build --locked --package commonfabric-core-wasm --target wasm32-unknown-unknown --release
bash check-wasm-size.sh
```

The WebAssembly test command runs the Cargo test executable in Node's
WebAssembly host. Its launcher invokes Rust's test entry point with zero
arguments. A WebAssembly trap fails the command, and this launcher runs the full
Rust test executable on every invocation. Run the native test command for test
filters and libtest options such as `--nocapture`. The browser target's Rust
standard library has no process argument source and the Node launcher invokes
the exported entry point directly.

The workspace keeps Rust's target panic strategies. A native release can unwind
to the server boundary required by CORE-76. A browser trap ends its WebAssembly
instance under CORE-77.

## Proposed browser size ceiling

The provisional CORE-17 ceiling is **250,000 gzip-compressed bytes** for the
release browser `.wasm`. It requires owner agreement before M1.

- The
  [cold-open target](../../docs/specs/compiled-row-runtime/01-targets-and-measurement.md#end-to-end-targets)
  gives 250 ms at the median and fixes the round trip at 50 ms.
- The proposal reserves a further 50 ms for server work, browser compilation,
  and rendering. That leaves 150 ms for transfer at an assumed 20 Mbit/s
  effective throughput, or 375,000 bytes, using decimal units.
- An assumed 125,000 compressed bytes cover the shell assets, session data,
  templates, and first-screen content fetched alongside the core. That leaves
  250,000 bytes for the browser module.

Run the cold-open measurement on the intended Home and room with an empty core
cache. Record the bytes transferred for the rest of the first screen under the
target's shell-cache conditions and measure effective throughput and time
outside transfer. Use the slower case to verify the allowance before the owner
approves the ceiling. The size gate measures the browser module with
`gzip -n -9`. When the host ships it, verify the on-wire compression against the
same sample build.
