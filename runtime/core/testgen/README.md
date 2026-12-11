# Core test generators

The scalar callback corpus exercises the canonical function installer and
interpreter. Every seed generates a closed program with a strict or inclusive
comparison, a typed branch and a helper call. Its three integer inputs select
both branches and test the comparison boundary. The expected values come from
integer arithmetic outside the interpreter. Each negative fixture changes one
boundary of an otherwise accepted program and checks the verifier's rejection
reason.

From `runtime/core/`:

```sh
cargo test --locked --package commonfabric-core-testgen
cargo build --locked --package commonfabric-core-testgen --example callback_cases
cargo build --locked --package commonfabric-core-abi
cargo build --locked --package commonfabric-core-wasm --target wasm32-unknown-unknown --profile wasm-release --no-default-features --features text,callback --target-dir target/text
node testgen/check-callbacks.mjs target/debug/examples/callback_cases target/debug/commonfabric-core-abi target/text/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm
```

The ABI check compares the full native and WebAssembly reply, including fuel for
successful runs and the coarse refusal for invalid callbacks. On failure, the
seed and mutated boundary identify the program. Its canonical request is
available in the JSON line emitted by `callback_cases`.

This corpus covers scalar control flow, lexical slot boundaries and closed
calls. Row schemas, handler plans, resource-limit inputs and policy decisions
need their own generators.
