---
name: perf-investigation
description: Investigate Common Fabric slowness end to end — measure it, attribute it to a phase and then to a cause, and land the fix wherever it turns out to belong. Use when something is slow, when it gets slower as the data grows, when asked to profile, benchmark, or measure a scaling curve, when a performance fix needs proving rather than asserting, or when the dashboard's benchmark tiles report a rise and the commit behind it has to be found. A slow pattern is the usual entry point; the cause is as often in the runtime.
---

# Performance Investigation

**First verify the pattern users open.** Follow the deployed link and trace the
benchmark entry point to the same application. Check the plan, data distribution
and visible interaction as described in `docs/development/BENCHMARKS.md`. For
Topics the application is `patterns/apps/topics/ui.tsx`. A named workload or
survey example alone cannot establish user-visible latency.

Compiled patterns run as verified IR plans over labeled rows inside the Rust
`cf` server (`runtime/core/`), backed by per-space SQLite stores, with a thin
browser/Wasm projection client (`runtime/core/wasm/`, `runtime/core/abi/`,
`runtime/client/`).
`docs/specs/compiled-row-runtime/01-targets-and-measurement.md` states the
latency, work-count, memory, and disk targets the system is held to;
`runtime/core/README.md` indexes the measurement binaries;
`docs/development/BENCHMARKS.md` owns CI benchmarking and trend tracking. This
skill is the map between a slow symptom and the layer that owns it.

## A slow symptom is an instrument, not the defect

The pattern or screen in front of you is where an investigation starts, not
where it ends. Wins split across layers, and which layer owns the bottleneck is
only knowable after measuring:

- **Pattern**: restructuring a view or handler so the compiler emits an indexed
  window or keyed seek instead of a full relation scan, or narrowing what a view
  subscribes to.
- **Compiler (`runtime/core/compiler/`)**: widening which idiomatic pattern
  shapes lower to indexed plans instead of falling back to scans.
- **Engine, store, and directory (`runtime/core/exec/`, `runtime/core/store/`,
  `runtime/core/server/`)**: eliminating redundant fsyncs, full scans on
  projection/fan-out, per-turn world rebuilds, or lock serialization that
  defeats group commit.
- **Client, Wasm, and UI (`runtime/core/wasm/`, `runtime/core/abi/`,
  `runtime/client/`, `runtime/ui/`)**: reducing wire/ABI decode churn, template
  projection overhead, or DOM updates.
- **Authoring guidance (`skills/pattern-dev/SKILL.md` or
  `skills/pattern-critic/SKILL.md`)**: adding a rule when a pattern was written
  the natural way and its cost was invisible at authoring time.

Always check both halves of any cost: making the runtime leaf cheaper for every
caller, and asking the runtime for less.

## A rise the dashboard reports

For Deno `deno bench` suites (`base/collections`, `base/js-values`,
`dashboard`), the Topics page and the Topics engine, the team dashboard ingests
the `bench-results` artifact and exposes `/bench/tiles.json` and
`/bench/steps.json` (`dashboard/README.md`, "Benchmark data as JSON"). Read
those before downloading GitHub artifacts. The same runs upload every Topics
engine timing, with its rows, pages and syncs, in a `compiled-row-bench-results`
(`topics-figures.jsonl`) artifact that the dashboard does not ingest
(`docs/development/BENCHMARKS.md`). Once the regression window is narrowed to a
few commits, use the instruments below.

## Instruments, cheapest first

Climb only as far as the question requires, and stop once an instrument names
the mechanism. Always run Cargo commands from `runtime/core/` so
`runtime/core/rust-toolchain.toml` stays active, and always time `--release`
builds.

**1. Per-request server work log (`CF_WORK_LOG`).** Documented in
`runtime/core/server/README.md` and implemented in
`runtime/core/server/src/directory/work.rs`. From the checkout root, for a
deployment initialized in `.cf/dev` and assets built by `deno task row-assets`,
run

```sh
CF_WORK_LOG=/tmp/work.jsonl bin/cf serve .cf/dev --assets runtime/core/target/row-assets
```

`bin/cf dev` handles local setup and interactive diagnosis. The checkout
launcher builds a debug binary. For comparable timings use the release
`commonfabric-row-server` with the deployment's `server.json` (see below).

Each line names the request (`subscribe`, `window`, `event`, `other`), reader
work (`rows_read`, `rows_decoded`, `pages_read`) and `writer` work (`rows_read`,
`pages_read`, `bytes_read`, `bytes_written`, `syncs`, `transactions`).
`projections` counts how often `project_with()` collected the rows of an
instance. It does not grow with the pages that other people have open. When it
grows with the cards of a page, a press does work for cards that it does not
touch. `runtime/core/server/tests/support/work_of_a_press.rs` compares such
growth with accepted numbers. Wall time in `micros` starts with the space `Turn`
already held and includes wake. Waiting for the space mutex and queueing in
`lookup_pool` both precede it (`runtime/core/server/src/session/socket.rs`).
Compare wire latency against `micros` at fixed RTT and payload size as
concurrency rises. A growing gap exposes queueing alongside transport and client
overhead. Compare one hot space with many independent spaces to distinguish the
mutex from the pool. For engine requests, the wait for the space's assigned
`row-engine` worker falls inside `micros`. Profile those threads separately from
the `row-directory` workers sampled by `load.py`.

**2. Load-narrowing soundness check (`CF_CHECK_LOADS`).** Implemented in
`runtime/core/server/src/exec_core/cursor.rs`,
`runtime/core/server/src/exec_core/window.rs`,
`runtime/core/server/src/exec_core/projection.rs`,
`runtime/core/server/src/directory/application/event.rs`, and
`runtime/core/server/src/directory/application/event/issues.rs`. Setting
`CF_CHECK_LOADS` to any value runs narrowed view reads, checked projections,
event handlers and the trigger queries of rules a second time against all
relations of the instance and panics if rows, labels, positions, dependencies,
bounds, or events diverge. Use it in tests after narrowing loads or adding
indexes. Leave it unset while collecting timings.

**3. Native Rust release workloads and floors (`runtime/core/`).** Isolate
server, store, search, and executor scaling without browser variance
(`runtime/core/README.md`):

- **Micro-floors and target checks**: `runtime/core/floors/`
  (`commonfabric-core-floors`, `runtime/core/floors/browser.mjs`) and
  `runtime/core/results.py` (`--check-targets`) establish raw SQLite, Wasm, and
  DOM lower bounds.
- **Gate A**: `runtime/core/workloads/document_control/` (`gate-a` and
  `gate-a-parked`). The release example takes a workload name, including
  `fabrichat`, `home` and `mixed` (`runtime/core/workloads/fabrichat/`,
  `runtime/core/workloads/home/`, `runtime/core/workloads/mixed/`). Search and
  effects are separate test targets. For bulk commit throughput the sequencer
  measurement is ignored by default.

  ```sh
  cargo run --locked --release -p commonfabric-core-workloads --example gate-a -- fabrichat
  cargo test --locked --release -p commonfabric-core-workloads --test search-embeddings --test effects-workload -- --nocapture
  cargo test --locked --release -p commonfabric-core-store --test sequencer bulk::consecutive -- --ignored --nocapture
  ```

- **Topics scale & server figures**: `runtime/core/workloads/topics/README.md`
  (`cargo test --release --locked -p commonfabric-core-workloads --test
  topics-figures -- --measure`).
  Reports `median_ms`, `p95_ms` and other timing statistics beside exact binding
  `rows_read`, `rows_decoded`, `pages_read`, `bytes_read`, `syncs`,
  `full_syncs`, and `sqlite_read_steps` across 100 / 1,000 / 10,000 topics and
  unrelated history.
- **Large mirrored store (1k–1M rows)**: `runtime/core/workloads/mail/README.md`
  (`target/release/examples/mail-store
  --work DIR --sizes ... --floor`, plus
  `mail-floors`), comparing server timings against a hand-written SQLite floor
  and tracking memory and disk amplification
  (`docs/history/plans/compiled-row-runtime/large-store-lane.md`).
- **Multi-user capacity**: the pinned Watershed `c4-highcpu-32` baseline in
  `docs/history/development/performance/2026-12-15-watershed-load-test/README.md`
  budgeted about 120 edits/s across ten-person Shared Note spaces. One hot room
  has a different limit. Compare offered and in-window throughput, receipt and
  peer p95, missed deliveries, RSS, file descriptors and WAL size. On Linux,
  `runtime/core/workloads/load.py` samples `row-directory` CPU and `wchan` with
  `--sample-workers`. `--replay` repeats cases and sampling from a JSONL file
  and `--table` summarizes results.

  ```sh
  ulimit -n 131072
  cargo build --locked --release --bin commonfabric-row-server --bin load_test
  python3 workloads/load.py --sample-workers note:600:60:1200:10:256 > sample.jsonl
  python3 workloads/load.py --replay sample.jsonl > replay.jsonl
  python3 workloads/load.py --table replay.jsonl
  ```

  The wrapper clears all `CF_*` variables. To vary `CF_DIRECTORY_WORKERS` or
  collect `CF_WORK_LOG`, run `runtime/core/workloads/src/bin/load_test/`
  directly. Use a fresh private directory per run. The fixture holds every test
  key. For more than 100 spaces set `ulimit -n 131072` in both shells.

  ```sh
  bin="${CARGO_TARGET_DIR:-target}/release"
  "$bin/load_test" seed ./case-data note 600 60
  CF_WORK_LOG=/tmp/work.jsonl "$bin/commonfabric-row-server" ./case-data/server.json
  # In another shell in runtime/core, set PORT to the printed port.
  "${CARGO_TARGET_DIR:-target}/release/load_test" run ./case-data/fixture.json "ws://127.0.0.1:${PORT}/ws" 1200 10 256
  ```

- **Browser startup budget**: `runtime/core/wasm/build-browser.sh` produces the
  artifact whose exports and gzip size `runtime/core/check-wasm-size.sh` checks
  against the ABI and `runtime/core/wasm-size-ceiling.txt`.

  ```sh
  ./wasm/build-browser.sh /tmp/browser.wasm
  ./check-wasm-size.sh --enforce --browser-abi /tmp/browser.wasm
  ```

**4. End-to-end wire and browser demo benchmarks
(`deno task bench-row-demos`).** Entry point:
`runtime/client/scripts/bench-demos.ts` (using
`runtime/client/scripts/bench-chrome.ts`,
`runtime/client/scripts/bench-fixtures.ts`, and
`runtime/client/scripts/bench-resources.ts`). Spawns release
`commonfabric-row-server` + Chrome over the five core demos (Home, FabriChat,
Lunch Poll, Shared Note, Topics), default stress/scale scenarios, and native
Rust workloads (`gate-a`, `topics-figures`), measuring browser `cold`/`reload`,
wire `wake`/`read`, per-action write latencies, RSS memory, and database sizes,
with optional 50 ms RTT (`--with-rtt`). Keep `--suite`, `--iterations`,
`--topics-snapshot`, and `CF_RELEASE_DIR` fixed across comparisons, and pass
`--no-record` during local experiments so
`runtime/core/workloads/demo-timings.jsonl` stays untouched.

For server wire latency without Chrome, run
`deno task bench-row-demos --only server --skip-rust-workloads --no-record`. The
report records `layers: "server"`. Passing `--layers server` to the CLI fails
argument validation. `runtime/client/scripts/bench-wire.ts` measures `sentBytes`
for the request and `payloadBytes` for request plus reply.
`runtime/client/scripts/bench-chat.ts` supplies reviewed sends,
`runtime/client/scripts/bench-topics.ts` checks topic results and
`runtime/client/scripts/bench-stress.ts` drives bursts and checks votes.

**5. Native CPU, lock, and syscall profiling.** Profile `cf` or a workload
binary built with `--release` (enable debug symbols if needed via
`CARGO_PROFILE_RELEASE_DEBUG=true`):

- On Linux (especially target server hardware): `perf record -g` /
  `perf report`, `pidstat`, and `/proc/<pid>/task/*/wchan` (as
  `runtime/core/workloads/load.py` collects for `row-directory` threads).
- On macOS: `samply record`, `sample`, or Instruments Time Profiler.
- Keep the measured workload uninstrumented when timing; collect `CF_WORK_LOG`
  or profiler captures in a companion run if logging perturbs sub-millisecond
  operations.

**6. Browser and Wasm profiling.** When server `CF_WORK_LOG` `micros` is small
but end-to-end browser latency is large, profile the browser side with Chrome
DevTools / CDP CPU profiling to separate WebSocket transit, Wasm decode
(`runtime/core/wasm/`, `runtime/core/abi/`), compiled-template DOM rendering
(`runtime/client/src/render/renderer.ts`), and `cf-*` component updates
(`runtime/ui/`).

**7. Local pattern tests (`bin/cf test`).** Run `bin/cf test <path> --seed 42`
(`docs/development/cf.md`) to reproduce logic or scaling behavior in an isolated
space with zero server or browser setup before promoting to a workload or
browser benchmark.

## Where cost comes from in this runtime

Seed list, not a boundary — these are the dominant cost shapes in the compiled
row stack:

- **Extra full syncs (`syncs` in `CF_WORK_LOG`).** The durable event budget (1.5
  ms median in `docs/specs/compiled-row-runtime/01-targets-and-measurement.md`)
  leaves room for one sync per write and zero on a cold read wake. Redundant
  `F_FULLFSYNC` or `fdatasync` calls on label writes, epoch claims, cold wakes,
  or background outbox drains dominate wall time even when CPU is idle.
- **Lock serialization defeating group commit.** Holding a per-space mutex
  across event execution and durable commit
  (`runtime/core/server/src/directory/create.rs`) serializes concurrent
  WebSocket writes one-by-one and prevents `Sequencer` batching under bursts.
- **Views or handlers falling off the indexed path.** View ordered indexes are
  lowered in `runtime/core/compiler/src/lower/view/list.rs`, handler ordered
  lookups in `runtime/core/compiler/src/lower/iteration.rs`, search indexes in
  `runtime/core/compiler/src/lower/search.rs`, and runtime ordered/inverse index
  probing lives in `runtime/core/exec/src/eval/indexed.rs`. When a pattern
  misses those paths, reads scan the whole relation — the tell in `CF_WORK_LOG`
  is `rows_read` growing linearly with table size while `rows_decoded` or the
  returned window stays fixed. A sort over rows already in the viewer’s
  projection can still take O(N log N) work with flat storage counters. Check
  the CPU profile and whether the installed instance can actually use the index
  in `runtime/core/server/src/exec_core/projection.rs`.
- **Browser mount breadth.** Named indexed window loads live in
  `runtime/core/server/src/exec_core/cursor.rs` and
  `runtime/core/server/src/exec_core/window.rs`. Compare a mounted UI with the
  same row query before attributing a full scan to the compiler.
- **Subscriber fan-out.** Under the space's `SpaceMutex`, `Live::release` in
  `runtime/core/server/src/directory/routing.rs` checks each subscriber, and
  `runtime/core/server/src/directory/application/bindings.rs` prepares the bound
  inputs. Vary viewers at fixed rows, and check projection reuse in
  `runtime/core/server/src/directory/engine.rs` and the invalidation conditions
  in `runtime/core/server/src/exec_core/world.rs`.
- **Signed gesture amplification.** Trace the signed JSON and signature byte
  array from `runtime/client/src/trusted/review.ts` through
  `runtime/core/server/src/directory/gesture.rs`. Compare `sentBytes` with
  writer bytes and WAL growth per committed gesture, preserving the evidence.
- **Writes on quiet paths.** Unexpected transactions or syncs on a read, reopen
  or empty drain warrant checking `LabelStore::write`, `Outbox::open` and
  `catalog.mark_open` for writes with no state change. Preserve durable recovery
  marks and verify reopen behavior.
- **Directory worker starvation.** `lookup_pool` in
  `runtime/core/server/src/http.rs` and the delivery semaphore in
  `runtime/core/server/src/directory/create.rs` use the budget from
  `runtime/core/server/src/launch.rs`. It defaults to available parallelism
  clamped to 8–32. Set `CF_DIRECTORY_WORKERS` to 1–128 to test whether more
  workers than CPUs help when synchronous writes block. Check `wchan` and CPU
  together.
- **Over-wide text search or unbounded candidate scoring.** Verify text search
  work stays bounded per `docs/specs/compiled-row-runtime/15-search.md` by
  inspecting matched rows and index entries read across store sizes.
- **Memory and disk amplification.** Measure resident memory (`VmRSS`/`VmHWM`
  minus an empty space, taken from outside the process) and `.sqlite` +
  `.sqlite-wal` bytes alongside latency — unbounded caches, retained snapshots,
  or oversized payloads (e.g., verbose cryptographic encodings) show up there
  before they trip latency on small fixtures.

## Measuring honestly

- **Always separate server time from client/network time.** Compare
  `CF_WORK_LOG` `micros` against client wall time (and browser paint time when
  on screen). A 50 ms RTT hides or mimics server work unless split at the
  boundary.
- **Read counts alongside times.** Always report `rows_read`, `rows_decoded`,
  `pages_read`, `syncs`, RSS, and DB+WAL sizes alongside latency. A speedup on
  100 rows that still scans `O(N)` fails at 10,000 or 1,000,000 rows.
- **Compare medians and p95, never bare means.** A single scheduler or disk
  stall skews a mean; see
  `docs/history/development/performance/2026-08-benchmark-headline-machine-noise.md`.
  Interleave before/after arms on matched fresh fixtures rather than running all
  of one arm then all of the other.
- **State hardware and sync characteristics.** Durable targets in
  `docs/specs/compiled-row-runtime/01-targets-and-measurement.md` ("Reference
  hardware") assume ~1 ms stable-media syncs. Calibrate native syncs with
  `cargo run --locked --release -p commonfabric-core-floors` (`F1-sqlite`). See
  `docs/development/compiled-row-reference-machine.md` for reference runs.
  `runtime/client/bench/server-controls/sync-check.ts` measures filesystem
  flushes. Measure multi-user capacity on target Linux hardware.
- **Never sleep to stabilize a measurement.** Wait on explicit protocol
  outcomes, frame deliveries, or DOM state
  (`docs/development/waiting-in-tests.md`).
- **Record the measurement context.** State the commit SHA, build mode
  (`--release`), machine, fixture size, sample count, and which arm is which.

## Landing a performance change

1. **Prove correctness and CFC soundness first.** Run the relevant compiled-row
   suites (including `CF_CHECK_LOADS=1` for read/load optimizations, plus
   `cargo clippy` on native and `wasm32`) so faster never means looser.
2. **Attach the evidence.** Include before/after median and p95 latencies, the
   fixture size(s), the work counts (`rows_read`, `pages_read`, `syncs`, memory,
   DB size) that moved, and the mechanism that moved them.
3. **Defend the gain.** Add or tighten a work-count assertion or release
   workload figure where the regression would otherwise go unnoticed.
4. **Archive decompositions.** If an investigation produces a point-in-time
   profile or floor study worth keeping, file it under
   `docs/history/development/performance/` following `docs/README.md` (see
   `docs/history/development/performance/2026-12-14-mirrored-store-floors/` as
   an example).
