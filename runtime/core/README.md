# Compiled row core checks and floors

Run the core checks from this directory. Cargo reads the Rust pin, components,
and Wasm target from `rust-toolchain.toml`. The Wasm test runner uses Node. The
Wasm build compiles SQLite with `clang`.

```sh
cargo fmt --all --check
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo clippy --locked --workspace --target wasm32-unknown-unknown --all-targets -- -D warnings
cargo test --locked --workspace --target wasm32-unknown-unknown --lib
python3 -B check-test-catalog.py
python3 -B -m unittest test_results.py floors/test_check_test_catalog.py
```

The catalog checks definitions, references, and ownership for the compiled row
specification. It reads test IDs from work packages and the execution plan's
assignment table. For tests described only in prose,
`floors/catalog-assignments.txt` lists the test ID and its work packages.

## Build directories

Each checkout builds into its own `target` directory here. Never let two
checkouts share a target or build directory, however it is configured. Cargo
names a workspace crate's intermediate products with a hash that covers the
crate's path relative to the workspace root, not the checkout's location. Two
checkouts therefore give their crates the same names. For a workspace crate,
Cargo treats a build as current when none of the crate's sources is newer than
it. A checkout whose sources are older than another checkout's last build
therefore uses that build's products instead of compiling its own.

A script that builds a second copy of the workspace, such as an older release,
gives that copy its own target and build directories, because a fixed path in
the caller's environment or Cargo configuration would otherwise apply to it too.

## Choosing what Cargo builds

Cargo turns on a dependency's features according to the packages a command
selects, and a crate built with other features, or over dependencies built with
other features, is a separate compilation that Cargo keeps beside the first in
`target/`. For example, `cargo test -p commonfabric-core-server` needs 132
compilations that `cargo test --workspace` does not, and
`cargo build -p commonfabric-core-cf` needs 75.

So a Cargo command run in this workspace selects the whole workspace and names
the targets it wants by kind and name:

```sh
cargo build --locked --workspace --bin cf
cargo test --locked --workspace --test space_admin_wire
cargo test --locked --workspace --features harness-binary/faults --test faults
cargo run --locked --example browser_vectors
```

Cargo selects only the package whose directory it runs in, so a command run from
inside a member, as a Rust test that starts Cargo is, needs `--workspace`.
`cargo run` has no `--workspace` option; run from this directory, it selects
every member. Where two packages have a target of the same kind and name, such
as the `store` tests of `commonfabric-core-store` and `harness-binary`, Cargo
builds and runs both, and a test name after `--` narrows what runs. Running
every test of one package, or a library's own tests alone, needs `-p`, which
builds that package's tests in a configuration of their own.

Some builds stay apart however they select packages. A plain `cargo build`
leaves off the features that only dev-dependencies turn on, such as `measure`,
`test-support` and Tokio's `test-util`, so `cf` built to run shares most of what
the tests build, but not all. The harness's `faults` feature builds
`harness-loop`, `harness-binary` and the crates above them again. Release
builds, WebAssembly builds and builds into another target directory share
nothing with the debug builds here. Release builds that benchmarks measure or
that are published keep the package selection they are measured or published
with.

The test runner's batches, `bin/cf`, and the scripts and tests that build a
binary follow this, but for the state inspector, which selects the third-party
crates it links against so that Cargo copies their archives where it looks.
Cargo's `resolver.feature-unification` setting, still unstable, resolves
features over the whole workspace whatever a command selects; once it is stable,
setting it to `workspace` makes this rule unnecessary.

## TLS clients

Every Rust TLS client builds rustls with the aws-lc-rs provider alone, and
offers the hybrid post-quantum group X25519MLKEM768 first, as that provider's
default order in the locked rustls does. The ring provider has no post-quantum
group. A test beside each client configuration checks its first group: in `cf`,
`client`, `server`'s HTTP connectors, and the harness's `knowledge`, `model` and
`web` crates. The `workloads` load test reuses `client`'s configuration. The
server's interconnect chooses its own groups, as `server/README.md` describes.

## Native store recovery

The native store counts both SQLite I/O and direct WAL validation reads on wake.
Label classes, policies, and grants load at the first request for label
metadata. A successful park requires all read connections to be closed.

The WAL writer removes old frames before writing a restarted cycle header.
Recovery rejects a complete frame whose salts disagree with the header and
discards an incomplete tail. Opening a sparse legacy log reconstructs the
complete partition head from its headers once and records the verified positions
for later wakes.

Offline derived builds use `Backfill::commit_chunk` to persist rows and their
input cursor together. The caller keeps the derived relation offline until the
build completes. `trim_batch_log` advances the history floor in steps and
releases the prior-value and argument blob references owned by each removed
batch. A row and an argument can hold independent references to the same value
above 512 bytes. Replay restores the original argument bytes.

## Bulk writes

The ordinary handler budget is 1,000,000 fuel. The first storage walk of an
admitted text or binary value can spend up to two additional units per payload
byte. Reads, control flow and repeated stores draw on the base budget.

The default sequencer queue allows 9 MiB including the envelope for an 8 MiB
event. A commit can write 12,288 WAL frames including padding. The sequencer
requests a passive checkpoint at 8,192 frames. From 12,288 frames on, a queued
event above 32 KiB waits outside its turn for up to three checkpoints. Smaller
events from other sessions can proceed. Later events from the same session keep
their order. At 18,432 frames a commit signals interruptible reads that have run
for at least 100 ms to end. At 24,576 frames a batch must drain the WAL first.
While a reader or checkpoint prevents a reset, smaller transactions with a
budget of 512 frames can proceed below 36,352 frames. Recovery accepts up to
36,864 frames (STORE-94 and STORE-96). SQLite syncs the commit once and also
syncs the header when starting a new WAL cycle.

On a confirmed page overflow the sequencer discards the attempted writes and
records a `CommitPages` refusal. It rebuilds the preceding events from their
checked writes. If a one-shot transaction hook already ran and the prefix needs
it, the caller must resubmit the batch. Other write failures require a reopen.

Measure consecutive file-backed commits from this directory. The test reports
rows and argument megabytes per second across 20 batches and compares the first
and last two batches.

```sh
cargo test --locked --release -p commonfabric-core-store --test sequencer bulk::consecutive -- --ignored --nocapture
```

## CORE-17 browser startup budget

The [first-screen budget](../client/src/boot/budget.ts) targets 470,000 gzip
bytes for Wasm and client JavaScript together. Wasm has a 250,000-byte target
and JavaScript, including the worker, has a 220,000-byte target. At 20 Mbit/s,
470,000 bytes take 188 ms to transfer. With one 50 ms round trip, that leaves 12
ms of the 250 ms median cold-open target for other bytes and work that cannot
overlap the transfer.

CI checks the production browser module's ABI and reports raw and compressed
sizes for both Cargo's output, without the names of its functions, and the final
build. This standalone check enforces
[a separate Wasm build ceiling](wasm-size-ceiling.txt) on the final build. Use
Binaryen 132 on `PATH` to reproduce the optimization step.

```sh
bash wasm/build-browser.sh target/row-browser.wasm
./check-wasm-size.sh --enforce --browser-abi target/row-browser.wasm
```

The final build traps at a panic without writing its text, because a module
without imports cannot show it. When the core stops, the error's cause in the
browser's console holds a stack such as `wasm-function[1234]:0x5a3c1`. To find
the place:

1. Check out the commit that made the module and run `build-browser.sh` with
   Binaryen on `PATH`, on the operating system that built the module. The build
   gives the same bytes there (CORE-18), but other numbers on another system.
2. Find the line of `1234` in `target/row-browser.wasm.names`, which names each
   function by its number. `rustfilt` makes the name readable. Equal functions
   share one of their names, and code that Binaryen or the layout step put
   together has none. The next line of the stack then tells more.
3. Repeat the steps that led to the panic in a native test, which prints its
   text and its place in the source.

A published `cf` has this file beside it in the artifact of its workflow run,
one for each operating system.

## Measuring floors

From `runtime/core`, the following commands emit JSON Lines. Use a Chromium
binary and Node with the built-in WebSocket client (Node 22 or later). The F5
browser benchmark uses the separate floors module. Use `browser.mjs --test` for
a two-sample correctness check. A native selector can be an entire floor such as
`F1` or one variant such as `F1-sqlite`. The minimum benchmark sample count
is 300. Native correctness tests cover the same code with smaller search
fixtures.

```sh
cargo run --locked --release -p commonfabric-core-floors -- > /tmp/native-floors.jsonl
node floors/browser.mjs "$CHROMIUM" > /tmp/browser-floors.jsonl
python3 results.py --smoke --floor /tmp/native-floors.jsonl --floor /tmp/browser-floors.jsonl
```

The browser floors use an HTTP endpoint in another process, a socket proxy with
25 ms of injected delay each way for F16, and three distinct Chromium processes
for F15c. F16 verifies one completed socket exchange per sample, a minimum
elapsed time of 50 ms, and a p95 of at most 100 ms to allow for scheduling
overhead in the local proxy and clients. F15 and F17 end at forced layout. F17
starts with one received response, so its floor can be composed with the network
floor. F15c includes dispatch and returns at the last completed layout, with a
separate sum of the three in-browser timings. F5 in Chromium amortizes clock
resolution over distinct Wasm entries. The browser's built-in performance clock
can quantize short samples.

The native floors use deterministic synthetic inputs and independently check
their outputs. SQLite probes count complete 4 KiB page reads and sync calls at
the VFS. On macOS, durable floors request `fullfsync`. The file-open floor
starts with no SQLite file open and leaves OS page-cache residency uncontrolled.
F20 uses an exact Euclidean fixture, rechecks the candidate frontier with
SEARCH-23, and observes live vector slots in SQLite's trace of sqlite-vec chunk
reads. It uses 64-vector chunks for small classes and 1,024-vector chunks for
larger classes. F18 uses a synthetic ASCII tokenizer and FTS5's page cache. Text
sizes count readable rows and add an equal denied set. Vector sizes count all
rows, half readable. The measurements exercise primitives on the local machine
and leave reference-hardware qualification to the measurement lane.

## Joining evidence

`results.py` accepts repeated `--floor`, `--control`, and `--figures` inputs in
JSON or JSON Lines. `--run-floor` and `--run-control` accept quoted command
strings and read their stdout as JSON. The default report requires all floor
variants and a control decision for every target. `--floors-only` validates
supplied floor observations for local smoke runs and is an alias for `--smoke`.
Publication requires a clean checkout and clean, revision-stamped observations.
Pass `--expected-main-revision SHA` with the full commit hash of `main` pinned
for the control measurements. The commit must be available locally, and every
measured control must record that hash as its `mainRevision`.
`--sqlite-vectors ordinary` selects the M4.10 ordinary-table alternative. The
search row shows both disk backends at 10 and 1,000 classes and marks any floor
over the search budget. Use `--check-targets` on reference-qualified engine
evidence to fail the gate on misses or figures more than five times their
floors. The script prints the record to stdout for the measurement lane to
publish under `docs/history/development/performance/` with the history index
entry after real controls are available.

- A floor record uses its variant name as `floor`. A control or engine record
  uses the exact spec row label as `target`.
- Floor and engine evidence carries `revision` with the full Git commit hash of
  the checkout it was measured from. All measured evidence carries a boolean
  `dirty` flag, which is `true` when that checkout has changes and must be
  `false` for publication. The floors read both from Git when they start, after
  building from the same checkout: `cargo run` rebuilds the native floors, and
  `browser.mjs` builds the floor Wasm module.
- A measurement includes `samples` in milliseconds, `count`, `medianMs`,
  `p95Ms`, `naiveCheck: true`, `endpoint`, `scope`, `hardware`, and `counts`.
  Counts are integers or per-sample `{min, max}` ranges.
- A control adds `mainRevision` and `rawEvidence`. Its independent counters are
  `rowsRead`, `rowsWritten`, `pagesRead`, `syncs`, `roundTrips`, `coreEntries`,
  and `wireBytes`, together with the counts specific to the operation. A control
  binding that cannot observe a count supplies `{unavailable: "reason"}` for
  that count. Server targets require a control unless M0.3 explicitly lists the
  operation and its reason for having no counterpart. TGT-16 covers search and
  mixed-kind targets. An explicit waiver for an exempt target supplies
  `{target, noCounterpart: true, reason, source}`.
- Targets using the F7 batch floor require `transactions` and `syncs` in both
  control and engine evidence.
- Engine figures use the same endpoint names as their controls and add the
  applicable operation counts. Durable events report `logRowsWritten`,
  `eventRowsWritten`, `indexEntriesWritten`, and `changeIndexEntriesWritten`.
  Text search reports `indexEntriesRead`, along with `indexEntriesWritten` for
  maintained text search after a write. Vector search reports `vectorsRead`.
  Mixed-kind targets add `plansEvaluated`, `plansLoaded`, and `plansSent`. Text
  edits using F26 also report `storeBytesWritten`. Reference-qualified inputs
  carry `referenceQualified: true`.

The live report covers all five target sections, including shared text.
Publication requires evidence for F24 through F29 in addition to the variants
the floor executables produce. Use `F24-10` and `F24-50` for plan delivery, and
`F27-local` and `F27-remote` for editor changes. The Gate A record verifier
checks the full mapping before reproducing its four-section ledger with the
measured equations.

The target-to-floor equations are in
[M0.7](../../docs/history/plans/compiled-row-runtime/m0-controls-and-floors.md#m07-floors).
