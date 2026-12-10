# Row pattern compiler

This compiler checks TypeScript against the existing pattern authoring types and
lowers a small subset into the local row engine's verified plan format. It never
evaluates the source while compiling.

Compile the public message-count fixture from the repository root:

```sh
deno task --cwd base/pattern-compiler compile test/fixtures/public-message-count.ts
```

The source declares the row schema, handler, and view in TypeScript. The
compiler resolves the authoring functions through their TypeScript symbols,
derives the storage schema from the declared types, and translates an append to
a row write. The engine supplies issuer and request identity. The source's
viewer-specific count lowers to a row query constrained to the current viewer.
Per-user statement tables restrict reads to the issuer. A separate fixture saves
drafts through a conditional append and verifies that other viewers cannot read
them.

Run the compiler tests and verify the compiled examples against JavaScript and
the two engine builds:

```sh
deno task --cwd base/pattern-compiler test
cargo build --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-engine
cargo build --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-wasm \
  --target wasm32-unknown-unknown --profile wasm-release
deno run --frozen --allow-read --allow-env \
  --allow-run=runtime/core/target/debug/commonfabric-core-engine \
  base/pattern-compiler/test/run-native.ts \
  runtime/core/target/debug/commonfabric-core-engine \
  runtime/core/target/wasm32-unknown-unknown/wasm-release/commonfabric_core_wasm.wasm
```

The last command accepts the native executable alone for a native-only run. The
harness runs the checked-in fixtures as ordinary JavaScript over the rows each
viewer can see and compares the views and rows with native results after each
event. With the WebAssembly build supplied, it also compares each raw response
across the two engines. It does not load arbitrary source as JavaScript.

## Supported source

- A single module with imports from `@commonfabric/pattern-language`, a default
  pattern, and named handlers exposed as bound verbs.
- Required `PerSpace<Row[]>` and `PerUser<Row[]>` statement tables with string
  Boolean, or prototype Integer fields. The prototype's PerSpace rows are public
  to admitted fixture viewers. PerUser rows use the engine's issuer scope.
- One statement append per handler path, optional Boolean branching, and literal
  or event field values.
- Named scalar view fields, immutable derived values, collection counts, and
  counts filtered by a strict equality over one row field.

Type errors and unsupported constructs report a file, line and column and
produce no plan. All four local service workloads compile from source at Cargo
build time. Rust verifies the artifacts at installation and the server tests pin
the canonical plan digests used by existing SQLite stores.

| Source                                                  | Behavior                                                            |
| ------------------------------------------------------- | ------------------------------------------------------------------- |
| [FabriChat](../../row-patterns/playable/fabrichat.ts)   | Issuer-stamped sends and flat thread replies, ordered messages      |
| [Home](../../row-patterns/playable/home.ts)             | Actor-scoped profiles, activated room and personal room listing     |
| [Topics](../../row-patterns/playable/topics.ts)         | Consecutive numbering, windowed board, author-controlled references |
| [Lunch Poll](../../row-patterns/playable/lunch_poll.ts) | Membership, three-color votes, own marks, and ranking               |

The local compatibility types describe existing storage keys and indexed row
surfaces. They preserve the wire contracts and do not specify a production
capability, portable policy, or language-level identity. Stable declaration
locks, portable CFC and label derivations, JSX templates, general numeric
expressions, search, and sub-pattern composition remain open.
