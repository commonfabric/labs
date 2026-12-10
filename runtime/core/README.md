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

## Browser size ceiling

The size gate currently uses a provisional scaffold guard of **250,000
gzip-compressed bytes**. The latency table provides no basis for choosing a byte
ceiling. The
[cold-open budget](../../docs/specs/compiled-row-runtime/01-targets-and-measurement.md#what-the-end-to-end-budgets-leave)
allows 250 ms at the median and spends 50 ms on the one round trip. The
remaining 200 ms is shared by waking the space, computing and delivering the
first screen, compiling the browser module, and rendering. The table assigns no
fixed portion of that interval to transfer.

Measure on the intended Home and room with an empty core cache. Record effective
throughput, when transfer overlaps server or client work, and the compressed
bytes for the shell assets, session data, templates, and rows delivered on the
same path. The remaining transfer budget and bytes determine a possible core
allowance for each workload. Use the tighter case when proposing a ceiling.

The owner must agree to the measured allowance before engine code starts. Once
that happens, record the agreed ceiling and set the gate to that number. The
gate measures the module with `gzip -n -9`. Verify on-wire compression against
the same sample build when the host ships it.
