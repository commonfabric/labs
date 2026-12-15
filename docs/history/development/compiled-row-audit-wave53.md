---
status: historical
created: 2026-12-13
archived: 2026-12-14
reason: "Wave 53 audit snapshot of compiled row runtime cutover readiness."
---

# Compiled row runtime v2 · Wave 53 cutover readiness

## 1. Executive verdict

**Hold M12. Engineering readiness is 7/10** on the
[Wave 46](compiled-row-audit-wave46.md) scale, up from 3/10 at Wave 46 and
[5/10 at Wave 50](compiled-row-audit-wave50.md). The stock server now recovers
outbound requests and schedules a live read across remote spaces. The browser
startup module still exceeds its enforced ceiling by **133,332 gzip bytes**. The
available deployment rehearsal still has **zero real entities compared**.

I count one point each for compilation, configured reads and calls, receipt
recovery, usable created roots, the pinned C.18 matrix, stock effects and
scheduled remote reads. The last two points credit functioning paths under the
configurations in C and D. They do not qualify every possible carry list. I
withhold three points for complete sharing and administration, release budgets,
and accepted rewrites on copies. The score measures engineering capabilities. It
is independent of how many audit rows close.

**Owner decisions required before M12** include scope, rulings, dropped
behaviors, differences and switch authority. Signing today would still leave
implementation and measurement work. Sections 3 and 4 separate the two.

**Scope.** I audited PR #10529 at `aa6594bda07ef37977b18bdc97b7b25bf76b321a`,
matching both local `compiled-row/v2` and `origin/compiled-row/v2` at start. The
51 files changed since the Wave 50 report merge `72025bb6b8` cover nine
implementation commits. I traced the integration paths and sampled assertions,
with parallel read-only reviews of administration, effects, peers, carry and
client protocols. I ran the local commands in section 5. I did not inspect
remote CI, run a deployment migration, test power loss or conduct an independent
security certification. Contract references use Git snapshot `8fb0510d0e50`
under `docs/specs/compiled-row-runtime/` for modules absent here. Crate paths
are relative to `runtime/core/`. Paths beginning with `directory/` are relative
to `runtime/core/server/src/`. Run numbers refer to section 5.

## 2. Dispositions

CLOSED means the original failure is corrected at the stated boundary. PARTIAL
means a named integration or acceptance step is missing. OPEN means the release
condition still fails. The two tables have different denominators. Wave 50 added
requirements beyond some original tests.

### Wave 50 findings

| Finding                                  | Status  | Evidence and limit                                                                                                                                                                        |
| ---------------------------------------- | ------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A · Instantiate receipt                  | CLOSED  | `3cd3115a32`, run 11. One durable ID after interrupted publication, recovery and resend.                                                                                                  |
| B · Bound applications and branches      | PARTIAL | `3cd3115a32`, run 11. Bound Inbox, offline sender, rebind and overlay reads work. Shipped Home delivery and full branch behavior remain outstanding.                                      |
| C · Stock effects and compiled demand    | PARTIAL | `172d8aeb95`, `b5535b1560`, `97bf0be06a`, `1ccd8ea82a`, run 12. All three modes dispatch events. Compiled demand reaches the single and pooled writers. The directory lacks that path.    |
| D · Scheduled reads and multiple mirrors | CLOSED  | `7588adb42b`, `25b1483ea9`, run 13. Ordinary CRAB subscriptions follow two remote spaces through updates and reconnect with independent projections. See the supported query shape below. |
| E · Real carry and continuations         | PARTIAL | `8775acf5c2`, run 16. Shipped views and both long bodies work on fixtures. Real comparison and owner acceptance remain absent.                                                            |
| F · Assertion fidelity and surfaces      | PARTIAL | `8775acf5c2`, `8f6ad52e31`, runs 17–18, 27. Room keys, real Chrome and the harness loop now have checks. LIFE-40 across retained behaviors remains unproven.                              |
| G · Release qualification                | OPEN    | `25b1483ea9`, `b5535b1560`, runs 14–15, 24. Scale probes improved. CORE-17 fails and M10.6 lacks qualifying samples.                                                                      |
| H · Cross-device leave                   | PARTIAL | `8775acf5c2`, run 19. A second client can recover the occurrence from Home in the fixture. The deployed adapter and restart path remain unverified.                                       |
| I · Continuous gates and documentation   | CLOSED  | `8775acf5c2`, runs 3, 7, 9–10, 25. Explicit native parity and marker steps, exact live roster and corrected role documentation.                                                           |

**3 CLOSED, 5 PARTIAL, 1 OPEN.**

### Wave 46 findings carried through Wave 50

| Original row                              | Status  | Implementation and verification                                                                                                                                                                                                                                  |
| ----------------------------------------- | ------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P0 #1 · C.8b → C.6 created root           | CLOSED  | `7e4f5bef9f`, `directory/routing.rs:342–375,509–549`. Run 11, `server/tests/spaces_directory.rs:750–897` resolves a distinct root, follows an event, restarts and retries against its receipt.                                                                   |
| P0 #2 · C.10–11 administration            | PARTIAL | `389677bf31`, `3cd3115a32`. Run 11, `server/tests/space_admin_wire.rs:125–179,226–518,784–858,1047–1149` covers save, invite, redeem, withdraw, recovery and branch edits. `directory/admin.rs:181–209` refuses application merges.                              |
| P0 #3 · M9 effects                        | CLOSED  | `172d8aeb95`, `b5535b1560`, `97bf0be06a`. Run 12, `server/tests/stock_effects.rs:776–878,1062–1137,1364–1457` proves the requested interrupted event and single settlement at a counting sink. C assesses the wider demand matrix.                               |
| P0 #4 · C.14 peer reads                   | CLOSED  | `dc62c36c26`, `7588adb42b`. Run 13, `server/tests/stock_two_servers.rs:400–505,1030–1089` exercises stock peers, grant changes, two live writers and reconnect.                                                                                                  |
| P0 #5 · M11.1/4/7 rewrites and transition | PARTIAL | `8775acf5c2`. Runs 16–18, 27, `runtime/transition/test/rehearsal.test.ts:156–240` and `base/pattern-language/parity/parity.test.ts:81–126`. Missing every-space comparison, browser parity and acceptance.                                                       |
| P1 #1 · C.18 pending contracts            | CLOSED  | `7e4f5bef9f`, `8775acf5c2`. Runs 9–10, `runtime/row-client/conformance/conformance.test.ts:206–245` checks 12/0/0 plus missing and duplicate rows.                                                                                                               |
| P1 #2 · M6 directory contention           | CLOSED  | `264f8c462b`, `25b1483ea9`, `b5535b1560`. Run 14, `server/tests/directory_scale.rs:148–315,607–762` measures parking, wake, busy neighbors and progress across a blocked read.                                                                                   |
| P1 #3 · C.17 sender role                  | PARTIAL | `7e4f5bef9f`, `3cd3115a32`. Runs 11 and 19, `server/src/describe/roles.rs:15–94` and `space_admin_wire.rs:861–874,986–1044`. Server delivery uses Inbox. The Home offer test supplies its own adapter.                                                           |
| P1 #4 · SHARE-18 repeated leave IDs       | CLOSED  | `b234e818ab`, `8775acf5c2`. Run 19, `base/pattern-language/fidelity/home-protocols/protocols.test.ts:201–245,313–372` shows stable retries and four distinct step IDs across two membership cycles. H assesses deployment.                                       |
| P1 #5 · M0.8 marker inventory             | CLOSED  | `a265af6a9c`, `8775acf5c2`. Runs 3, 25, `tasks/check-ruling-markers.ts:32–61,79–129` and `tasks/check-ruling-markers.test.ts` check stale, malformed, unknown, ruled, missing and repeated markers.                                                              |
| P1 #6 · M12.5 imports and cycle           | CLOSED  | `a265af6a9c`. Runs 1–2, 26. `runtime/row-client/integration/{fabrichat-browser,profile-smoke}.ts` owns the drivers. Shared inputs remain in `base/pattern-language/fidelity/fabrichat/conversation.ts`.                                                          |
| P1 #7 · PLAN-5 declarations               | CLOSED  | `a265af6a9c`, `8775acf5c2`. Run 7, `base/pattern-language/src/mod.ts:6–8` and `test/table-parity.test.ts:146–175` in that package. Dialog helpers are separate. Cargo printed the table for comparison.                                                          |
| P1 #8 · CORE-17 and M10.6                 | OPEN    | `49dded25b8`, `d99cccd7a3`, `25b1483ea9`. Runs 15, 24, `wasm-size-ceiling.txt:1` and `server/tests/two_servers.rs:1694–1758`. The size gate fails. Fanout asserts overlap and bytes without an upper time limit.                                                 |
| P2 #1 · SERVER-6 and shared encoder       | CLOSED  | `a265af6a9c`, `b234e818ab`. Runs 4, 19. `tasks/check-host-boundary.ts:26–29,48–50` covers both shell trees. `runtime/shell/src/row/join-link.ts:3,77–83` shares Home's encoder. `row-shell.test.ts:426–439` and `protocols.test.ts:222–225` pin the same digest. |

**10 CLOSED, 3 PARTIAL, 1 OPEN** against Wave 50's 7/6/1. The three newly closed
original rows are P0 #3, P0 #4 and P1 #4.

## 3. Engineering work and evidence limits

### A and B · Creation, bindings and branches

**A is verified at the interruption Wave 50 identified.**
`directory/admin.rs:149–156` passes the client event ID and next position.
`exec/src/space_instance/admin.rs:473–491,1178–1272` resolves a pending prepare
against the durable batch and associates the actor and event digest with the
minted instance and position. `directory/receipts.rs:105–119,210–229` can
rebuild provenance and the receipt index from that creation. In run 11,
`space_admin_wire.rs:784–858` blocks the provenance rename after sync, checks
the index is absent, reopens, queries the outcome and resends. The returned ID
matches the sole surviving instance. The test covers an interrupted publication.
Other storage failures need separate evidence.

**Persisted inputs and overlay reads work.**
`directory/application/mod.rs:131–243,285–381` loads persisted value bindings
into the compiler's paired singleton slots. The branch path reconstructs base
keys, adds overlay candidates and reads bindings at the fork.
`directory/application/event.rs:273–282` uses that same projection. In run 11
the owner disconnects, a sender delivers, the owner reconnects to summary 1 and
records an item. An invalid rebind fails. A valid one changes the visible rows
and the new owner input survives restart. The branch test sees base plus
overlay, isolates the main receipt and replays the branch reply after reopening.

Two limits matter for cutover.

- `server/tests/space_admin_wire.rs:861–874,986–1044` installs an inline Inbox
  with a writer `record` verb. The shipped
  `patterns-row/system/home-protocols/main.tsx:44–80,103–123` uses
  `deliverOffer` and owner-only `recordSpace`. Run 19 exercises those through an
  in-memory Home fixture. Install that pattern on a directory server and repeat
  the offer, summary and owner operations over signed connections.
- `directory/admin.rs:181–209` refuses an entire merge containing application
  events. Run 11 explicitly expects that refusal at
  `space_admin_wire.rs:1133–1147`.
  `directory/application/event.rs:283–305,403–435` permits enqueues only on
  main. LIFE-21 and LIFE-23 in
  [lifecycle](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md)
  require recording unsent effects and replaying events individually with
  outcomes. Add those paths and assert a mixed merge, including a refusal.

### C · Effects reach three modes with different capabilities

Run 12 launches the stock executable with `--effects`
(`server/tests/stock_effects.rs:739–773`).
`server/src/main.rs:155–185,206–210,247–249` checks loopback and development
origins before resolving the static directory and selects the effects registry.
`server/src/config.rs:156–178` distinguishes the configured pool from the
creation directory. The four `server/tests/dev_origins.rs:139–305` cases include
bad settings with a missing static directory.

| Writer           | Event after interruption                                                                                                             | Compiled TSX demand                                                                                                                  |
| ---------------- | ------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------------------------------------------------------------------------------------------ |
| Single           | Recovery with a stable delivery key                                                                                                  | `embed` waits for a subscription. Equal parameters coalesce, distinct ones dispatch separately. Restart can settle without a viewer. |
| Configured pool  | Recovery before reconnect, receiver update and parking                                                                               | Equal demand coalesces and settles without an attached viewer.                                                                       |
| Signed directory | Restart retries the reserved request, updates the receiver and preserves the ungranted neighbor. Live reply and parking also tested. | No corresponding derived activation in the subscription path.                                                                        |

See `stock_effects.rs:776–913,990–1137,1268–1288,1364–1457`. The single
compiled-demand test and the directory recovery test observe **two HTTP attempts
with one key**. Logical deduplication requires sink cooperation. The compiled
case records one row and the HTTP response body `done`. It establishes transport
and settlement, leaving embedding quality and search results untested.

**Remaining implementation gap.**
`server/src/exec_core/outbox.rs:117–136,264–285,677–739` handles public derived
records, caller parameters and demand keys. `directory/routing.rs:342–375`
releases and stores the read subscription.
`directory/application/event.rs:403–435` accepts only bytes or text for an
enqueue. The directory test uses `application(false)` and provisions a grant
directly in a stopped store. If a carried pattern needs directory demand, wire
in the derived activation and record path, then repeat the compiled subscription
and restart test there. This is a source finding. I did not run a failing
directory embedding request.

### D · Real scheduling with a limited query shape

`server/src/peers/host/scheduler.rs:159–210,344–378,505–595` takes a normal
subscription, groups input stages by peer and allocates separate listeners.
`server/src/peers/host.rs:550–606,675–753,1034` sequences work per source before
acquiring permits, with eight slots per connection and 16 shared. Run 13 holds
17 same-source requests behind a wake and gets a different source's reply on the
same connection. The application case follows two spaces on one remote server,
keeps narrow and wide subscriptions live, unsubscribes one, reuses its ID and
observes both sources after restart
(`server/tests/stock_two_servers.rs:943–1089`).

The union is a hand-assembled executable plan
(`stock_two_servers.rs:575–642,718–725`). The scheduler requires a configured
instance and rejects parameters. The live exporter requires a single strict scan
and reads an index page of up to 65,537 rows
(`server/src/peers/host/live.rs:222–269`). Before selecting workloads that need
parameterized pushdown, repeat M10.3 on the stock path with two matching rows
held fixed as the source grows from 100 to 10,000. Run 15 uses the lower-level
peer fixture.

### E · A working carry map still needs real data

`runtime/transition/src/native.ts:27–40` compiles
`patterns-row/apps/topics/ui.tsx:378–395` with its shipped projections.
`runtime/transition/src/maps.ts:57–99` splits UTF-16 text and
`runtime/transition/src/verify.ts:38–50,157–188` rejoins all projected parts.
Run 16 verifies three distinct outcomes.

- `runtime/transition/test/transition.test.ts:482–522` splits a surrogate pair
  at 32,768 in a 32,769-unit comment. Owner, member and outsider have 12, 12 and
  3 matches and zero differences.
- `runtime/transition/test/rehearsal.test.ts:197–240` carries one 65,537-unit
  topic and one comment under a one-topic limit. It expects 7, 7 and 2 matches
  and **one comment text difference each** for owner and member. The short
  comment is trimmed (`ui.tsx:207`). This fixture deliberately detects a
  difference.
- The child CLI exits 1 on synthetic-only success with `--require-actual-carry`
  (`rehearsal.test.ts:156–194`). The option checks aggregate
  `topics.carried + comments.carried > 0`. Differences independently fail the
  command. One populated kind can leave another empty even in strict mode
  (`runtime/transition/rehearsal.ts:173–197,239–251,334–339,378–381`). Require a
  disposition for each expected kind and check omissions before accepting a
  report. Detached arguments and replies remain inventory skips
  (`runtime/transition/src/topic-inventory.ts:86–99,142–165`).

The [recorded Estuary copy](https://github.com/commonfabric/labs/blob/3d7060ff52f3ecc9a248a0764c911d9e45aa80d9/runtime/transition/REHEARSAL-REPORT.md) had
159,813 decoded heads, no current ACL and no required labels on 220 Topic
arguments or 289 comments. Zero real writes, zero real comparisons. The 509
synthetic commits are separate. I did not rerun that snapshot. Neither that
record nor run 16 supplies the every-space, per-member browser comparison
required by M12.1.

### F · Room identity and live clients

Run 27 counts **439 map entries, 84 covered (19.1%) and 355 dropped**. These
include registration templates and fixtures. The harness executes the mapped
counterparts. It did not execute 439 original tests.

| Map        | Covered | Dropped |
| ---------- | ------: | ------: |
| FabriChat  |      43 |     225 |
| Topics     |      20 |      65 |
| Home       |      14 |      34 |
| Lunch Poll |       7 |      31 |

Run 17 exercises six traces over two routes.
`base/pattern-language/parity/test/scenarios.ts:861–901,1679–1685,1706–1717`
instruments the catalog and selection keys. Two actors switch between `garden`
and `Greenhouse` with identical headings and reload. This closes the title-only
hole. It checks keys in one catalog. The original
`patterns/integration/fabrichat-created-room-multi-runtime.test.ts:114–133`
compares a returned address to stored addresses under both execution modes.
Confirm the change in identity representation for the carried behavior. The
rendered parity route substitutes `runtime/row-client/integration/parity-dom.ts`
(`parity/test/native.ts:91–109`). LIFE-40 still requires retained counterparts
to pass through browser controls.

Run 18 adds distinct evidence.

- **C.12** `e2fc3b489c`,
  `runtime/cli/lib/row/live-admin.test.ts:122–145,193–234,257–285` runs the CLI,
  recovers an interrupted call, clears its journal and retrieves saved source
  and lock.
- **C.15** `runtime/shell/test/row-shell-browser.test.ts:94–242` exercises
  actual Chrome, linked-device join, Wasm rendering, three clicks from 1 to 4
  and reload at position +3. The test supplies a link recorder and navigates to
  the root separately. `row-shell-directory.ts:131–153` **stops the directory
  and opens the same SQLite store in single-space mode** for executable
  dictionaries. Verify a continuous join through first render on the intended
  deployment. `row-shell-live.test.ts:348` covers a required update with a
  substitute page.
- **C.16**
  `runtime/cf-harness/src/row-adapter/live-delegation.test.ts:256–282,379–383,494–530`
  runs the prompt loop for seven model turns with six tool calls, a scripted
  sandbox and fixture model. The native server retains exactly one branch after
  a rejected deletion. This tests job orchestration with real server state and a
  controlled model.

### G · Release qualification remains open

**CORE-17 failed with exit 1.** Run 24 repeated the optimized build in
`.github/workflows/compiled-row-core.yml:100–119` with Binaryen 132.0.0. The
final ABI check passed before size enforcement failed.

| Stage            | Raw bytes | Gzip bytes |
| ---------------- | --------: | ---------: |
| Cargo            | 1,174,978 |    426,435 |
| Deduplicated     | 1,031,742 |    402,779 |
| Layout           | 1,007,012 |    383,332 |
| Enforced ceiling |           |    250,000 |

**M10.6 passed the executable assertions.** Run 15, release, two test processes,
nine repeats per cell, no `LIBSQLITE3_FLAGS`. All times below are medians in
microseconds. Single reads decoded two rows and returned two records. The proxy
counted 6,224 bytes per pair, 124,480 per fanout and a separate 21,416-byte
handshake. Every fanout sent 20 requests and received 20 replies in one wave,
with peak concurrency 20 in each RTT condition.

| Injected RTT (ms) | 20 spaces | 100 rows | Source compute | 10,000 rows | Source compute |
| ----------------: | --------: | -------: | -------------: | ----------: | -------------: |
|                 0 |     2,250 |      526 |            318 |         397 |            208 |
|                20 |    22,393 |   20,889 |            490 |      20,882 |            503 |
|                50 |    52,338 |   50,956 |            529 |      50,881 |            494 |

Run 30 repeated the same command alone. Counts and bytes were identical. At
0/20/50 ms RTT the fanout medians were 3,306/24,310/54,503 µs. For 100 rows the
elapsed medians were 803/21,573/51,601 µs and source compute was 544/1,035/1,024
µs. For 10,000 rows the corresponding triples were 759/21,043/51,245 µs and
503/697/801 µs.

Both 50 ms fanout medians fall below 55 ms. The fixture uses a hand-built plan
and reuses a prepared batch over 19 small sources and one large source
(`server/tests/two_servers.rs:118,1180–1209,1694–1758`). It asserts a time
**floor** equal to injected delay. For
[M10.6](../../plans/compiled-row-runtime/m10-two-servers.md), run the stock path
against floors and matched M6 controls, separate compute and calibrated network
delay, and measure first, changed and new-viewer reads at both sizes.
[Measurement rules](../../specs/compiled-row-runtime/01-targets-and-measurement.md)
require 30 fresh samples for a median and 300 for p95. At 50 ms RTT the
median/p95 limits are 55/90 ms for cold views and 70/130 ms from parked disk.

**Directory scale passed its relative guards.** Run 14 used a debug build on a
shared machine while other checks ran. Startup reconciliation is bounded by
available parallelism up to eight workers (`directory/create.rs:512–563`). The
100-wake test holds eight recoveries open simultaneously, then verifies every
history and receipt. Active stores/data descriptors went from 100/1,500 to 0/0
on parking. The smaller test went from 25/375 to 0/0. These counts establish
overlap and file release. They leave the 100-parked-space 40/100 ms target and
memory per parked space unmeasured.

- With another space stalled, the neighbor committed in 161.157542 ms and read
  its receipt in 483.125 µs. In the separate two-space test, idle/hot p95 was
  555.483291/615.842792 ms for commit and 3.029708/13.8555 ms for receipt. The
  guard allows four times baseline plus 100 ms (`directory_scale.rs:413–455`).
- With 93 spaces, 92 neighbors each supplied 20 samples per arm. The hot space
  logged 16 counted full-fuel events and eight writes with receipts. Pooled
  idle/loaded p95 in µs was 1,940,381/1,652,366 for commit and
  1,729,034/1,459,523 for receipt. Worst per-neighbor ratios were
  1.1233474743090277 and 1.08370413369021 against a 4× limit
  (`directory_scale.rs:607–708`). A favorable ratio can coexist with
  second-scale absolute latency. Use the release arm with 300 samples per
  neighbor for qualification.

### H · The occurrence is recoverable in the protocol

`base/pattern-language/fidelity/home-protocols/protocols.ts:83–116` reads Home
on each attempt. Both IDs use the 32-byte space ID and the full 32-byte Home row
ID. The target commits first. The surviving Home row lets a fresh client derive
the same IDs after a lost reply. Run 19 checks the repeated target step, cleanup
and confirmed absence in each cycle
(`protocols.test.ts:201–217,359–372,814–847`).

A repository search for `runLeaveProtocol` and `membershipRow` found only the
helper and its test as TypeScript implementations or callers. The
[fixture limits](../../../base/pattern-language/fidelity/home-protocols/README.md)
include keeping both writers alive. The documented ordering requires finishing
cleanup before rejoin. `patterns-row/system/home-protocols/main.tsx:44–66`
updates an existing membership in place and removes by space ID. Rejoining
before cleanup could therefore reuse the old occurrence. This is an inference.
Implement the client adapter, enforce that ordering or make cleanup conditional
on the occurrence, and interrupt the two commits across server restart and a
second device.

### I · Gate coverage

`.github/workflows/compiled-row-core.yml:42–60,85–88` runs markers on every PR
and native parity for the compiled-row build paths.
`tasks/test-topology/gates.ts:139–166` registers both gates and
`base/pattern-language/deno.jsonc:16–18` adds a Cargo-enabled test task. The
native test retains a permission skip for restricted lanes. Run 7 executed its
assertion. These are workflow definitions and local results. Required branch
protection was not checked.

`runtime/row-client/conformance/matrix.ts:786–811,917–920` checks the exact
multiset of live names before returning. `runner.ts:29–42` propagates errors and
any non-pass. The Home protocol README at lines 71–84 distinguishes generic
sender support from fixture-only Home delivery.

## 4. Owner sign-off checklist for M12

1. **Freeze scope.** Name the patterns, data kinds, members, identity bindings,
   ACLs, deployment modes, M9 connectors and M10 views. Decide whether Home
   carries. For LIFE-34, omit unlabeled values, obtain eligible sources or
   settle a specification change first. Never infer public labels.
2. **Record decisions.** Resolve or accept as built each of the 53 marked
   requirements under D19. Separately resolve the applicable Q1–Q23 decisions in
   `8fb0510d0e50` (`decisions.md:91–120`), including services, defaults and
   missing bindings. Inventory validation conveys no owner approval.
3. **Approve behavior and budgets.** Reinstate or explicitly drop each of the
   355 proposed omissions. Review identity semantics, trimming and all other
   differences. Require browser parity, the deployment-specific fixes above and
   qualifying measurements. Require CORE-17 reduction or a formal specification
   and budget decision supported by cold-open data. A waiver alone leaves the
   enforced job red.
4. **Accept M12.1 and verify M12.2.** Require a fresh rehearsal on copies of
   every space after the final change, per-kind omissions, browser comparisons
   for each member and real-data targets. Confirm a closed deployment with
   monitoring, visible work counts and a successfully tested backup restore.
5. **Authorize M12.3 separately.** Stop admission everywhere, drain and sync,
   transition fresh copies with only the transition principal admitted, then
   rerun comparison. Review the result before opening. On rejection discard the
   target and resume the originals. After opening retain the originals unwritten
   for the agreed archive period and repair forward. Confirm live documentation,
   phased removal and plan archival separately under
   [M12.4–6](../../plans/compiled-row-runtime/m12-cutover.md).

## 5. Exact verification command log

**All 23 requested commands passed.** Of the additional checks, only run 24
failed. Commands ran from the repository root on macOS arm64, Deno 2.9.8, Cargo
1.93.0. The order below groups results by subject. Jobs overlapped. PASS means
exit 0. Test counts are passes, with zero failed and zero ignored unless noted.
Deno steps are nested. Run 9 and run 10 each execute the delegation case from
run 11 through `runtime/row-client/conformance/mod.ts:159–183`. Repeated cases
do not increase coverage.

The 12 live contracts were connect, resolve, describe, read, follow, call,
outcome-recovery, restart-and-generation, surface-adapters, create,
invite-and-redeem and delegation. RowDriver, cf-harness and cf each also passed
as an adapter. This roster does not measure full browser journeys.

```sh
export CARGO_TARGET_DIR="$PWD/runtime/core/target" NO_COLOR=1
unset LIBSQLITE3_FLAGS

# 1 PASS · Production imports follow layout order.
deno task check-dependency-direction

# 2 PASS · 0 new cycles, 2 allowlisted.
deno task check-package-cycles

# 3 PASS · 146 markers, 53 requirements, 44 files, 0 errors.
deno task check-ruling-markers

# 4 PASS · 478 files, 14 trees.
deno task check-host-boundary

# 5 PASS · Specs 239fc839, 25 manifest rows, 2 kernel files, 679 citations in 95 files.
deno task check-cfc-correspondence

# 6 PASS · 6 entries, 18 plans (1 + 1 + 1 + 9 + 1 + 5).
deno task check-row-patterns

# 7 PASS · 1 test, 1 native step.
deno test -A --frozen base/pattern-language/test/table-parity.test.ts

# 8 PASS · 627 paths, 63/63 groups. Deno warned about 12 ignored npm build scripts.
deno task check

# 9 PASS · 114 messages, 156 addresses, 80 delegations, 20 identity vectors. 12 live contracts and 3 adapters.
deno run -A --frozen runtime/row-client/conformance/runner.ts

# 10 PASS · 1 test, 3 steps. 12 passed, 0 failed, 0 pending live contracts.
deno test -A --frozen runtime/row-client/conformance/conformance.test.ts

# 11 PASS · spaces_directory 12, space_admin_wire 8.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test spaces_directory --test space_admin_wire

# 12 PASS · stock_effects 13, dev_origins 4, effects_outbox 39, connectors_http_model 10.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_effects --test dev_origins --test effects_outbox --test connectors_http_model

# 13 PASS · stock_two_servers 4, two_servers 19. One ignored peer_node subprocess entry started by its parent.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_two_servers --test two_servers

# 14 PASS · 8 tests in 106.61 s. See G for all scale measurements.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test directory_scale -- --nocapture

# 15 PASS · 1 passed, 19 filtered. See G.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test two_servers m10_6 -- --nocapture

# 16 PASS · 2 tests, 11 steps (5 transition, 6 rehearsal).
deno test -A --frozen runtime/transition/test/transition.test.ts runtime/transition/test/rehearsal.test.ts

# 17 PASS · 1 test, 8 steps including all 4 rewrites.
deno test -A --frozen base/pattern-language/parity/parity.test.ts

# 18 PASS · 4 tests, 5 steps (CLI 1, Chrome 1, live shell 1, harness 2).
deno test -A --frozen runtime/cli/lib/row/live-admin.test.ts runtime/shell/test/row-shell-browser.test.ts runtime/shell/test/row-shell-live.test.ts runtime/cf-harness/src/row-adapter/live-delegation.test.ts

# 19 PASS · 2 tests, 14 steps. Compiled Home had 7 queries, 5 handlers and 3 templates.
deno test -A --frozen base/pattern-language/fidelity/home-protocols/protocols.test.ts runtime/shell/test/row-shell.test.ts

# 20 PASS · No formatting diff.
cargo fmt --manifest-path runtime/core/Cargo.toml --all --check

# 21 PASS · Native workspace, 0 warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --workspace --all-targets -- -D warnings

# 22 PASS · Wasm workspace, 0 warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --workspace --target wasm32-unknown-unknown --all-targets -- -D warnings

# 23 PASS · Wasm ABI without default features, 0 warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --package commonfabric-core-abi --no-default-features --target wasm32-unknown-unknown --all-targets -- -D warnings

# 24 FAIL · Exit 1 after ABI validation. CORE-17 exceeds the ceiling by 133,332 gzip bytes.
( cd runtime/core && work=$(mktemp -d) && npm install --offline --ignore-scripts --no-save --prefix "$work" binaryen@132.0.0 && PATH="$work/node_modules/.bin:$PATH" bash wasm/build-browser.sh "$work/browser.wasm" && ./check-wasm-size.sh --enforce --browser-abi "$work/browser.wasm" )

# 25 PASS · 1 test, 5 steps.
deno test -A --frozen tasks/check-ruling-markers.test.ts

# 26 PASS · 0 unused import map entries, 1 allowlisted exception.
deno task check-unused-deps

# 27 PASS · Entries, covered and dropped per map in F.
deno eval --frozen 'for (const name of ["fabrichat","topics","home","lunch-poll"]) { const { decisions } = await import("./base/pattern-language/parity/"+name+".ts"); console.log(name,decisions.length,decisions.filter(d=>d.status==="covered").length,decisions.filter(d=>d.status==="dropped").length) }'

# 28 PASS · 11,404 files.
deno fmt --check

# 29 PASS · 10,219 files.
deno lint

# 30 PASS · Repeat with no other audit jobs running. 1 passed, 19 filtered.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test two_servers m10_6 -- --nocapture

# 31 PASS · 1 report checked independently of the repository exclusions.
deno fmt --no-config --check docs/development/compiled-row-audit-wave53.md
```
