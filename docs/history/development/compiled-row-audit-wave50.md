---
status: historical
created: 2026-12-13
archived: 2026-12-14
reason: "Wave 50 audit snapshot of compiled row runtime cutover readiness."
---

# Compiled row runtime v2 · Wave 50 cutover readiness

## 1. Executive verdict

**Hold M12. Engineering readiness rises from 3/10 to 5/10.** A freshly created
root survives a real socket round trip and restart. All 12 C.18 contracts pass.
The strongest reason to hold is that the deployment still has no demonstrated
way to move and compare its actual carried data. A second reason is that an
instance creation can commit before the server records how to recognize a retry.

I used the [Wave 46](compiled-row-audit-wave46.md) ten-capability scale.
Compilation, configured reads and calls, and receipt recovery on the tested
event path retain three points. Created roots and the required 12-row matrix
earn two. I withhold five for complete sharing and administration, deployed
effects, scheduled remote reads, release budgets and accepted rewrites on
copies. M9 and M10 are conditional on the carry list. I have no owner decision
excluding them. Passing a test earns credit only for the capability it
demonstrates.

**Owner decisions are separate.** Section 4 lists five decisions. Even immediate
approval of all five would leave engineering work on crash recovery, application
integration, qualification and deployment rehearsal.

**Scope and confidence.** I compared `8318541e507c` with
`af098c066da23fd641cd09ff637ee2f0f2ea24d5` (126 changed files), the local
`compiled-row/v2` and `origin/compiled-row/v2` tip for PR #10529. I reviewed the
integration paths below, sampled callers and assertions, and cross-checked
parallel read-only reviews of the directory, effects, peers and migration.
Checks are local. I did not run a production migration, certify security, test
device power loss or verify remote CI. **Trace** identifies code evidence. I
distinguish untested consequences from reproduced behavior. Paths starting with
a crate are under `runtime/core/`. Contract references **C** use the separate
Git snapshot `8fb0510d0e50` under `docs/specs/compiled-row-runtime/`.

## 2. Wave 46 dispositions

CLOSED means the specific Wave 46 defect is fixed at the named boundary. PARTIAL
means implementation exists and part of the acceptance condition remains unmet.
OPEN means the release condition still fails. Run IDs refer to section 5.

| Finding                                  | Status  | Merged code and verification                                                                                                                                                                                                                                                                                                                        |
| ---------------------------------------- | ------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P0 #1 · C.8b → C.6 created root          | CLOSED  | `7e4f5bef9f`, `server/src/directory/routing.rs:288–336,456–500`. Run 10, `server/tests/spaces_directory.rs:765–897` resolves a distinct stable ID, describes, subscribes, adds 42, checks delta, window and revocation, reopens, queries the receipt and retries without a second delta.                                                            |
| P0 #2 · C.10–11 administration           | PARTIAL | `389677bf31`, `server/src/directory/views.rs:169–227`, `receipts.rs:158–238`. Run 10, `server/tests/space_admin_wire.rs:125–179,226–366,370–518` covers save across restart, invitation preview, redemption, withdrawal, branch and reviewed recovery. Save replay does not cover interrupted instantiate or branch application reads. See A and B. |
| P0 #3 · M9 effects                       | PARTIAL | `26efdea795`, `377e00f0c2`, `server/src/queue/worker.rs:365–370,406–423`. Run 11, `server/tests/stock_effects.rs:561–608,678–725` shows two subscribers, separate demand coalescing and a killed event worker with two HTTP attempts, one key and one settled result. The binary and compiler paths still diverge. See C.                           |
| P0 #4 · C.14 peer reads                  | PARTIAL | `dc62c36c26`, `server/src/main.rs:166–188,220–222`. Run 12, `server/tests/stock_two_servers.rs:168,212–232,393–436,461–505` launches two actual binaries and checks reads, reconnect, mirrors, fences and revocation. The test supplies the signed stage over a private socket. See D.                                                              |
| P0 #5 · M11.1/4/7 rewrite and transition | PARTIAL | `38c694f010`, `0de74b87e8`, `e067cc7ccf`, `f84cfc1663`. Runs 17–18 and 33, `base/pattern-language/parity/parity.test.ts:81–126` and `runtime/transition/test/rehearsal.test.ts:121–153`. There are 84 mapped counterparts but no accepted every-space rehearsal. See E and F.                                                                       |
| P1 #1 · C.18 pending rows                | CLOSED  | `7e4f5bef9f`, `runtime/row-client/conformance/matrix.ts:868–895`, `runner.ts:39–42`. Runs 9 and 27, `conformance.test.ts:207–237` pins the exact names and 12/0/0. The runner fails any emitted non-pass. The test enforces completeness.                                                                                                           |
| P1 #2 · M6 directory contention          | CLOSED  | `264f8c462b`, `server/src/session/socket.rs:631–657`, `directory/create.rs:165–170,262–295,559–578`. Run 13, `server/tests/directory_scale.rs:148–202,302–396` shows parking and wake with receipts, concurrent writes and progress during a blocked receipt read. See G for scale limits.                                                          |
| P1 #3 · C.17 sender role                 | PARTIAL | `7e4f5bef9f`, `server/src/describe/roles.rs:15–94` and `directory/application/event.rs:146–155,242–258`. Run 10, `space_admin_wire.rs:629–747` proves sender admission on List.add with the owner online. Run 14 exercises offline offers through a fixture. See B.                                                                                 |
| P1 #4 · SHARE-18 rejoin and leave        | PARTIAL | `b234e818ab`, `base/pattern-language/fidelity/home-protocols/protocols.ts:96–115`. Run 14, `protocols.test.ts:197–217,307–368` proves identical retry IDs per cycle and four distinct IDs across two lost-reply cycles. The caller still has to retain the occurrence. See H.                                                                       |
| P1 #5 · M0.8 marker inventory            | CLOSED  | `a265af6a9c`, `tasks/check-ruling-markers.ts:11–18,32–61,79–129`. Runs 3 and 26 verify the pinned manifest, malformed, stale, unknown, ruled, missing and multiple markers. Owner acceptance remains separate.                                                                                                                                      |
| P1 #6 · M12.5 imports and cycle          | CLOSED  | `a265af6a9c` moves both drivers to `runtime/row-client/integration/{fabrichat-browser,profile-smoke}.ts` and shares `base/pattern-language/fidelity/fabrichat/conversation.ts`. Runs 1–2 and 28 pass.                                                                                                                                               |
| P1 #7 · PLAN-5 declaration parity        | CLOSED  | `a265af6a9c`, `base/pattern-language/src/mod.ts:6–8` and `deno.jsonc:6–11` in that package separate the dialog subpath. Run 7, `test/table-parity.test.ts:146–175` executes Cargo and compares the printed table. See I for continuous enforcement.                                                                                                 |
| P1 #8 · CORE-17 and M10.6                | OPEN    | `d99cccd7a3` and `b234e818ab` change peer batching and `store/src/binding/probe.c:298`. Run 15 exercises `server/tests/two_servers.rs:1694–1758`. Run 25 fails the enforced ceiling in `.github/workflows/compiled-row-core.yml:105–110`. Neither budget is qualified.                                                                              |
| P2 #1 · SERVER-6 and shared encoder      | CLOSED  | `a265af6a9c`, `b234e818ab`. `tasks/check-host-boundary.ts:26–29,48–50` covers both row shell trees. `runtime/shell/src/row/join-link.ts:3,77–83` imports Home's `steps.ts:6–17`. Runs 4 and 14 include the common fixed digest in `protocols.test.ts:220–227` and `row-shell.test.ts:426–439`.                                                      |

**Total · 7 CLOSED, 6 PARTIAL, 1 OPEN.** Four P0s remain partial.

## 3. Defects and residual seams

### P0 · A. A committed instance can lack its wire receipt

**Trace, crash consequence inferred.** In
`server/src/directory/receipts.rs:158–166,198–211` the directory looks up the
retry key, executes administration, then indexes the result. The pending cursor
at lines 240–262 belongs to a different path. `directory/admin.rs:149–156`
passes no client event ID to instantiate.
`exec/src/space_instance/admin.rs:575–578,1132–1159` admits with `None`, mints
from fresh ingress and writes the instance. If the process stops between that
write and indexing, retrying a non-root creation can mint a second instance. The
executor's own prepare record contains actor, batch, ingress and change
(`admin.rs:621–655`). It cannot reconstruct the missing client event ID. Run 10
proves recovery of a grant and a conditional save. Neither exercises this
interval. Persist the operation key and minted result with the write, then
interrupt publication and assert one surviving ID on resend.

### P0 · B. Bound applications and branches need their own live checks

**Trace.** The admin path writes instance bindings
(`exec/src/space_instance/admin.rs:1150–1159,1199–1201`).
`server/src/directory/application/mod.rs:84–115,146–153` scans relation rows and
leaves `BrowserPolicy.inputs` at its empty default.
`exec/src/client/image.rs:330,445–497` builds world inputs from that map. Both
read and event evaluators also receive empty bindings
(`directory/application/read.rs:77–86`, `event.rs:207–224`). The Home owner is
required by `patterns-row/system/home-protocols/main.tsx:33,48,105–107`. The
fixture supplies the owner directly (`protocols.test.ts:493–505`). Expect a gap
in owner-dependent Home operations. I did not reproduce a Home failure on a live
deployment. Require a directory installation with real inputs, offline delivery,
owner reconnect, summary, record, rebind and restart.

There is a separate **P1** branch limitation. Application subscriptions reject a
branch in `directory/views.rs:483–486`, and application events require main in
`directory/routing.rs:456`. Description, source and metadata tests at
`space_admin_wire.rs:423–489` cannot establish LIFE-21. Check an application
read against base plus overlay before and after a branch write.

### P0 · C. Effects work on a bound writer only

**Trace and run 11.** `server/tests/stock_effects.rs:409–437` injects a registry
into `start_effect_admission` and calls `serve`. The crash child runs the test
executable with demand off. I found no production caller of that constructor.
`server/src/main.rs:27–67,177–215` starts the ordinary core,
`queue/worker.rs:91–95` defaults to no binding and
`exec_core/dispatch.rs:110–112` rejects outstanding enqueues. Created spaces
take a separate dispatch path that rejects changes beyond the four row
operations (`session/socket.rs:631–657`,
`directory/application/event.rs:260–269`).

Even with a registry, the compiler's `embed` demand query
(`compiler/src/lower/search.rs:295–322`) takes two parameters
(`compiler/src/lower/derived.rs:91–102,183–196`).
`server/src/exec_core/outbox.rs:445–453` skips parameterized queries. The writer
evaluates with no arguments and accepts only bytes or text (lines
47–50,205–209), while the compiler enqueues a record. The hand-built demand
fixture at `stock_effects.rs:176–213` misses this. Bind the intended deployment
modes, support the compiled request shape and repeat event and demand
interruption against the binary and a counting sink. One logical delivery here
required an idempotent sink.

### P0 · D. Stock peers work below the application scheduler

**Trace and run 12.** The stock source opens a pinned export database
(`server/src/peers/host.rs:88–111`). The test provisions `export.sqlite`
separately from `local.sqlite`. The local interface dispatches individual reads
and subscriptions (lines 1045–1055,1112–1128). I found no production call to
`PeerPool::fanout` (559–570) from a compiled view. Require a normal subscription
whose compiled plan reads two remote spaces, then changes and reconnects without
a test client submitting stages.

**P1, trace.** A route has one active mirror. A second subscription replaces and
releases the previous one, and a different submission digest is refused
(405–431,575–614). Keep distinct live subscriptions per peer and test two
concurrent consumers with independent projections.

### P0 · E. The measured real carry is empty

**Recorded result.** I did not rerun the production snapshot.
[The rehearsal record](https://github.com/commonfabric/labs/blob/3d7060ff52f3ecc9a248a0764c911d9e45aa80d9/runtime/transition/REHEARSAL-REPORT.md) reports
159,813 decoded heads from one September 9 Estuary copy. All 220 Topic arguments
and 289 comments lacked required labels. The current ACL was absent. Zero real
entities were written or compared. The 509 successful writes and zero
differences belong to a separate synthetic workload. Run 18 verifies the
distinction on fixtures. `runtime/transition/rehearsal.ts:193–197,300–306,356`
can exit zero with `actual.compared === false`. Require an explicit per-kind
disposition for every empty comparison before treating the result as a release
gate.

**P1, trace.** Metadata alone does not supply a carry map.
`runtime/transition/src/topic-inventory.ts:86–99,142–165` counts detached
arguments and their replies as skipped. The rehearsal compiles special
projections over a fidelity board (`src/native.ts:5–15,38–46`). The shipped
`patterns-row/apps/topics/ui.tsx:402–409` lacks the two named views expected by
`src/maps.ts:68–98`. Also, the map splits a long comment after 32,768 UTF-16
units. The board stores the continuation separately
(`base/pattern-language/fidelity/topics/board.ts:289–295`), the projection
selects only `c.text`, and `src/verify.ts:148–175` compares against the full
body. Exercise 32,769 units on the carried plan and verify all parts before
declaring a mismatch or accepting data loss.

### P1 · F. A mapped test can check less than its original

The four maps contain 439 original IDs, including registration templates and
fixture files (`base/pattern-language/parity/test/inventory.ts:8–57`). Run 29
counts 84 covered (19.1%) and 355 dropped. I counted map entries. The harness
did not execute 439 original tests.

| Map        | Covered | Dropped |
| ---------- | ------: | ------: |
| FabriChat  |      43 |     225 |
| Topics     |      20 |      65 |
| Home       |      14 |      34 |
| Lunch Poll |       7 |      31 |

**Verified mismatch.** `parity/fabrichat.ts:20–24` credits room identity.
`patterns/integration/fabrichat-created-room-multi-runtime.test.ts:114–133`
compares stored addresses with the returned address in both execution modes.
`parity/test/scenarios.ts:1172–1176` checks buttons and a heading. Two distinct
rooms with the same title could satisfy those observations. Restore the identity
assertion or record the narrower behavior as dropped.

Run 17 checks two routes over five traces
(`parity/test/scenarios.ts:1640–1700`). The rendered route uses a substitute DOM
(`parity/test/native.ts:91–109`,
`runtime/row-client/integration/parity-dom.ts:1–8`). LIFE-40 requires a browser.
Run 16 adds real native servers. The CLI invokes the actual entry point
(`e2fc3b489c`, `runtime/cli/lib/row/live-admin.test.ts:122–145,285`). The shell
substitutes the page and drives three gestures through an update (`2937e03358`,
`runtime/shell/test/row-shell-live.test.ts:323–391,607–669`). The harness
directly invokes the delegated adapter
(`runtime/cf-harness/src/row-adapter/live-delegation.test.ts:135–210`). A
browser boot and a complete agent job remain unverified.

### P1 · G. Budget and scale qualification

**CORE-17 failed.** Run 25 used Binaryen 132.0.0. Cargo produced 1,174,978 raw /
426,435 gzip bytes, deduplication 1,031,742 / 402,779, and layout 1,007,012 /
**383,332**. The ABI check reached size enforcement. The excess is **133,332
bytes** against 250,000. Keep continuous enforcement and remeasure the stripped
startup module after reductions.

**M10.6 passed its assertions.** Runs 15 and 32 used two test processes, nine
repeats per cell, 20 requests and replies in one wave, a peak of 20, 124,480
bytes per fanout, 6,224 per pair and a separate 21,416-byte handshake. The
second run had no other audit jobs running. These are repeated-read diagnostics
in milliseconds on a shared Mac.

| Injected RTT | Fanout | Fanout repeat run | Single 100 rows, first run | Single 10,000 rows, first run |
| -----------: | -----: | ----------------: | -------------------------: | ----------------------------: |
|            0 |  2.711 |             3.243 |                      0.773 |                         0.786 |
|           20 | 23.186 |            23.886 |                     21.223 |                        21.111 |
|           50 | 52.752 |            54.154 |                     51.349 |                        51.108 |

Both 50 ms results fall below 55 ms. The test asserts overlap and bytes, with no
upper latency assertion. It reuses a prepared batch across 19 small spaces and
one large space, with a hand-built plan and up to eight incoming workers
(`server/tests/two_servers.rs:117,675–706,1180–1209,1694–1758`,
`server/src/peers/node.rs:353–382`). The stock loop processes calls serially per
connection (`peers/host.rs:510–517`). The default store requests disabled SQLite
allocation counters before initialization and keeps the existing configuration
if SQLite is already initialized (`store/src/binding/probe.c:294–300`). Qualify
stock first, changed and new-viewer reads at both scales with calibrated RTT,
separate compute, floors and M6 controls. Require 30 fresh samples for median
and 300 for p95, cold views 55/90 ms and parked disk 70/130 ms
(`01-targets-and-measurement.md:90–108,281–310,598–607`).

**Directory diagnostics.** Run 30 dropped 25 open stores and 375 data
descriptors to zero. With A stalled, B committed in 131.539875 ms and read its
receipt in 441.708 µs. The test's idle/hot commit p95 was 86.488584/155.576875
ms and receipt p95 was 532.917/575.5 µs. These are 20 observations per condition
with a four-times-baseline plus 100 ms guard. Startup still reconciles stores
serially (`directory/create.rs:399–423`). Exercise 100 concurrent wakes and
93-space full-fuel contention in creation mode before claiming M6.4/5.

**Separate lifecycle run 33.** `exec/tests/lifecycle_gate.rs:471–546,631–678`
exercised a 100,000-row migration with 92 neighbors. The worst neighbor
(space 10) went from 25.355625 to 57.748833 ms p95. The migrating space went
from 38.992875 to 43.243542 ms over 782 concurrent writes. The suite checks an
eightfold limit and durable state after reopening. These executor measurements
do not exercise directory dispatch.

### P1 · H. The second leave is distinct only with a retained position

The helper includes the little-endian membership position. Its test holds that
value across fresh clients in a local variable. The join result contains role
and root address, and the protocol returns a frame (`protocols.ts:14–19,54–82`).
I found no shipping leave caller persisting the position or recovering it after
removal on a different device. C `23-sharing-and-invitations.md:204–213`
requires independent retries. Specify how clients recover the same occurrence,
restart between target and Home commits and resume on a second device.

### P2 · I. Gate coverage and documentation

The package test task lacks Cargo permission
(`base/pattern-language/deno.jsonc:14–17`). I found no explicit native table
parity or marker invocation in the workflow or `tasks/test-topology/gates.ts`.
Add both to a required lane and pin the surface roster in the standalone runner
as well as its test. Currently `matrix.ts:881–889` accepts any nonempty set of
passing adapters. The Home protocol README at
`base/pattern-language/fidelity/home-protocols/README.md:77–81` still describes
all compiled verbs as writer-only. Update it to distinguish generic role support
from the remaining Home integration work.

## 4. Owner sign-off before M12

1. **Carry scope and LIFE-34.** Freeze the patterns, data kinds, identity
   bindings, ACLs and required M9/M10 services. Leave unlabeled documents behind
   under the current rule, obtain suitable labeled sources or change the
   governing specification first. Do not silently infer public labels for
   pre-CFC snapshots.
2. **D19 and contracts.** Rule on each of the 53 built requirements or record
   acceptance as built for each open row. Resolve the separate Q1–Q23 register
   in C `decisions.md:91–120`, including Home data, required services and
   missing identity bindings. The two inventories are not interchangeable.
3. **M11.7 behavior.** Accept or reinstate each of the 355 proposed drops.
   Require equivalent assertions and browser evidence for retained behaviors.
   Decide every remaining difference per carried pattern.
4. **CORE-17.** Keep the switch on hold pending reduction or explicitly record a
   budget exception with cold-open evidence and the required specification
   decision. An owner hold leaves the enforced gate red. Do not raise the
   ceiling merely to pass.
5. **M12.1–3.** Accept the last every-space rehearsal with per-member browser
   comparisons, omissions and real target measurements. Confirm the idle
   deployment, monitoring and a tested backup restore. Separately authorize the
   switch after draining and syncing all spaces, transitioning fresh copies and
   reviewing the final report. On rejection discard the target and resume the
   originals. On opening retain the unwritten archive for an agreed period and
   repair forward.

See [M12](../../plans/compiled-row-runtime/m12-cutover.md) and
[LIFE-34–44](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md). No
owner acceptance, deployment change or removal is implied by this review.

## 5. Exact verification command log

Local macOS arm64, Deno 2.9.8, Cargo 1.93.0. Commands start at the repository
root. Deno tasks and tests in runs 1–7, 9, 14, 16–18 and 26–28 used
`export CARGO_TARGET_DIR="$PWD/runtime/core/target"`. Both release fanout runs
used `unset LIBSQLITE3_FLAGS`. IDs index the commands by subject. PASS means
exit 0. Test counts are passes with zero failures and zero ignored unless
stated. Deno reports outer tests and nested steps separately. Repeated commands
and nested native tests are not independent coverage.

**Required runs 1–22 all passed.** Additional run 25 failed with exit 1.

The live rows were connect, resolve, describe, read, follow, call,
outcome-recovery, restart-and-generation, surface-adapters, create,
invite-and-redeem and delegation. RowDriver, cf-harness and cf also passed
individually. The delegation adapter reruns a named Rust case and checks that it
executed (`runtime/row-client/conformance/mod.ts:159–183`). The 12 contracts
exclude OS mount, inspector and full browser journeys.

```sh
# 1 PASS · Production imports in layout order.
deno task check-dependency-direction

# 2 PASS · 0 new cycles, 2 allowlisted.
deno task check-package-cycles

# 3 PASS · 146 markers, 53 requirements, 44 files, 0 errors.
deno task check-ruling-markers

# 4 PASS · 475 files, 14 source trees.
deno task check-host-boundary

# 5 PASS · Specs 239fc839, 25 manifest rows, 2 kernel files, 679 citations in 95 files.
deno task check-cfc-correspondence

# 6 PASS · 6 entries, 18 plans (1 + 1 + 1 + 9 + 1 + 5).
deno task check-row-patterns

# 7 PASS · 1 test, 1 step, Cargo executed.
deno test -A --frozen base/pattern-language/test/table-parity.test.ts

# 8 PASS · 627 paths, 63/63 groups.
deno task check

# 9 PASS · 1 test, 3 steps. 12 passed, 0 failed, 0 pending live contracts.
deno test -A --frozen runtime/row-client/conformance/conformance.test.ts

# 10 PASS · spaces_directory 12, space_admin_wire 5.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test spaces_directory --test space_admin_wire

# 11 PASS · stock_effects 7.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_effects

# 12 PASS · stock_two_servers 2, two_servers 19, 1 ignored peer_node subprocess entry (line 1218).
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_two_servers --test two_servers

# 13 PASS · directory_scale 6.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test directory_scale

# 14 PASS · 2 tests, 14 steps.
deno test -A --frozen base/pattern-language/fidelity/home-protocols/protocols.test.ts runtime/shell/test/row-shell.test.ts

# 15 PASS · 1 passed, 19 filtered. See G.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test two_servers m10_6 -- --nocapture

# 16 PASS · 3 tests, 3 steps (CLI, shell, harness).
deno test -A --frozen runtime/cli/lib/row/live-admin.test.ts runtime/shell/test/row-shell-live.test.ts runtime/cf-harness/src/row-adapter/live-delegation.test.ts

# 17 PASS · 1 test, 8 steps including all 4 rewrites.
deno test -A --frozen base/pattern-language/parity/parity.test.ts

# 18 PASS · 2 tests, 9 steps including 4 transition and 5 rehearsal checks.
deno test -A --frozen runtime/transition/test/transition.test.ts runtime/transition/test/rehearsal.test.ts

# 19 PASS · Clean, no formatting diff.
cargo fmt --manifest-path runtime/core/Cargo.toml --all --check

# 20 PASS · Native workspace, 0 warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --workspace --all-targets -- -D warnings

# 21 PASS · Wasm workspace, 0 warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --workspace --target wasm32-unknown-unknown --all-targets -- -D warnings

# 22 PASS · Wasm ABI without default features, 0 warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --package commonfabric-core-abi --no-default-features --target wasm32-unknown-unknown --all-targets -- -D warnings

# 23 PASS · 11,400 files checked.
deno fmt --check

# 24 PASS · 10,215 files checked.
deno lint

# 25 FAIL · 383,332 > 250,000 gzip bytes.
cd runtime/core && work=$(mktemp -d) && npm install --offline --ignore-scripts --no-save --prefix "$work" binaryen@132.0.0 && PATH="$work/node_modules/.bin:$PATH" bash wasm/build-browser.sh "$work/browser.wasm" && ./check-wasm-size.sh --enforce --browser-abi "$work/browser.wasm"

# 26 PASS · 1 test, 5 steps.
deno test -A --frozen tasks/check-ruling-markers.test.ts

# 27 PASS · 114 messages, 156 addresses, 80 delegations, 20 identity vectors. 12 contracts plus 3 adapter lines passed.
deno run -A --frozen runtime/row-client/conformance/runner.ts

# 28 PASS · 0 unused import map entries, 1 allowlisted exception.
deno task check-unused-deps

# 29 PASS · Totals, covered and dropped by map in F.
deno eval --frozen 'for (const name of ["fabrichat","topics","home","lunch-poll"]) { const { decisions } = await import("./base/pattern-language/parity/"+name+".ts"); console.log(name,decisions.length,decisions.filter(d=>d.status==="covered").length,decisions.filter(d=>d.status==="dropped").length) }'

# 30 PASS · 6 passed. See G.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test directory_scale -- --nocapture

# 31 PASS · 256/256 synthetic redeem IDs agreed between shell and Home.
deno eval --frozen 'import {consumeRowJoin} from "./runtime/shell/src/row/join-link.ts";
import {deriveProtocolEventId} from "./base/pattern-language/fidelity/home-protocols/protocols.ts";
const address="cf://server.invalid/did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL/~space";
for(let i=0;i<256;i++){
  const id=new Uint8Array(16).fill(i), href="https://shell.invalid/row/join?address="+encodeURIComponent(address)+"&invite="+id.toHex()+"#"+new Uint8Array(24).toBase64({alphabet:"base64url",omitPadding:true});
  let sent; const page={location:{href},history:{replaceState(){}},top:null,self:null};
  await consumeRowJoin({redeem(r){sent=r.clientEventId}},page).join();
  if(sent!==deriveProtocolEventId(id,"redeem").toHex()) throw Error(String(i))
}
console.log("256 matched")'

# 32 PASS · 1 passed, 19 filtered. See G.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test two_servers m10_6 -- --nocapture

# 33 PASS · 12 passed, 0 ignored. See G.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-exec --test lifecycle_gate -- --nocapture
```

The repository formatter excludes documentation. The independent report check is
`deno fmt --no-config --check docs/development/compiled-row-audit-wave50.md` (1
file, exit 0).
