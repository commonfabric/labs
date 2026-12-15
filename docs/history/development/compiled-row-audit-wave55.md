---
status: historical
created: 2026-12-13
archived: 2026-12-14
reason: "Wave 55 audit snapshot of compiled row runtime cutover readiness."
---

# Compiled row runtime v2 · Wave 55 cutover readiness

## 1. Executive verdict

**Hold M12. Engineering readiness stays at 7/10.** The progression is
[Wave 46](compiled-row-audit-wave46.md) 3/10 →
[Wave 50](compiled-row-audit-wave50.md) 5/10 →
[Wave 53](compiled-row-audit-wave53.md) 7/10 → Wave 55 **7/10**.

The directory accepts a signed save of the shipped Home and delivers offline
offers. A second device can finish a private leave after both servers restart.
Directory subscriptions can activate compiled demand. Indexed live pushes now
work at 10,000 rows.

I retain the seven points for compilation, configured reads and calls, receipt
recovery, created roots, C.18, stock effects and scheduled peer reads. The three
remaining points each require a complete outcome.

- **Sharing and administration.** Application events replay individually, but a
  merge still defers durable removals until after it discards the branch. This
  violates the ordering in LIFE-23. Section 3 separates the verified order from
  its inferred interruption risk.
- **Release budgets and gates.** CORE-17 exceeds its ceiling by 133,332 gzip
  bytes. The peer timing diagnostic cannot establish M10.6. The release stock
  peer suite failed on shutdown in all three standard runs. A separate parallel
  read across 100 parked spaces measured **638.483/843.955 ms** median/p95
  against 40/100 ms.
- **Accepted rewrites on copies.** LIFE-40 lacks browser evidence for the
  retained counterparts. The available rehearsal compared **zero real
  entities**. No every-space result establishes M12.1.

**Owner action is separate.** Section 4 lists five decisions. Approval cannot
supply a missing implementation, a measurement or a passing size check. I found
no basis in this checkout to mark the switch authorized.

**Scope and confidence.** PR #10529, 2026-12-13, local
`bce3b383762df5a7b72c252970d15b792a7d247e`. Both `compiled-row/v2` and
`origin/compiled-row/v2` resolved to this local commit at start. Five
implementation commits changed 27 files since the Wave 53 report merge
`83ef9c6ab7`. I traced the main paths, sampled supporting tests, cross-checked
parallel read-only reviews of branches, Home, effects and peers, and ran the
commands in section 5. This is local functional and release evidence. It
excludes remote CI and branch protection, deployment changes, independent
security certification and a fresh production rehearsal. For contracts missing
from this checkout I used `git show` at `8fb0510d0e50` under
`docs/specs/compiled-row-runtime/` for SHARE-18 and the owner questions.

## 2. Dispositions

CLOSED means the named failure is corrected at the stated boundary. PARTIAL
identifies an unfulfilled part of the requirement. OPEN means an enforced
release condition fails. The two tables overlap. Run numbers refer to section 5.
Rust crate paths start at `runtime/core/`, `directory/` and `peers/` at
`runtime/core/server/src/`, and bare Rust test filenames at
`runtime/core/server/tests/`. TypeScript paths starting with `parity/` or
`fidelity/` start at `base/pattern-language/`.

### Wave 50 · A–I

| Finding                                     | Status  | Implementation and verification                                                                                                                                                                                                                                   |
| ------------------------------------------- | ------- | ----------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| A · Instantiate receipt                     | CLOSED  | `3cd3115a32`, `directory/admin.rs:149–156`, `directory/receipts.rs:160–174,208–229`. Run 12, `space_admin_wire.rs:785–858` recovers one minted ID after interrupted publication, lookup and resend.                                                               |
| B · Bound applications and branches         | PARTIAL | `3cd3115a32`, `2f23317085`, `adb985bc31`. Runs 11–13, `space_admin_wire.rs:989–1384` and `stock_effects.rs:1604–1735` close the Home, overlay, mixed application and unsent-effect cases. `directory/admin.rs:191–236` still defers removals.                     |
| C · Stock effects and compiled demand       | CLOSED  | `172d8aeb95`, `b5535b1560`, `97bf0be06a`, `2f23317085`. Run 13, `stock_effects.rs:776–1149,1394–1599`. All three modes dispatch events and activate compiled demand. Pool demand during process death remains untested.                                           |
| D · Scheduled reads and independent mirrors | CLOSED  | `7588adb42b`, `25b1483ea9`, `436372cd4b`, `2938a88a59`. Runs 14–15, `stock_two_servers.rs:1136–1365` exercises both indexed scales, progress and separate projections. See section 3 for the release failure and query limits.                                    |
| E · Real carry and continuations            | PARTIAL | `8775acf5c2`, `1187c79761`. Run 18, `runtime/transition/test/rehearsal.test.ts:156–300`. Strict mode checks each kind and the shipped views reassemble long bodies. The deployment comparison remains empty.                                                      |
| F · Assertion fidelity and surfaces         | PARTIAL | `8775acf5c2`, `8f6ad52e31`, `e2fc3b489c`. Runs 19–20, 28. `parity/test/scenarios.ts:861–901` asserts keys. `parity/test/native.ts:91–109` still substitutes a DOM.                                                                                                |
| G · Release qualification                   | OPEN    | `49dded25b8`, `d99cccd7a3`, `436372cd4b`. Runs 15–17, 25, 32–33. `wasm-size-ceiling.txt:1` fails. `two_servers.rs:1694–1758` lacks the required latency samples.                                                                                                  |
| H · Cross-device leave                      | CLOSED  | `1187c79761`, `adb985bc31`. Run 20, `runtime/shell/test/row-shell-live.test.ts:665–834` exercises the exported adapter, both restarts and a different delegate with and without remaining access.                                                                 |
| I · Continuous gates and role documentation | CLOSED  | `8775acf5c2`, runs 3, 7, 9–10, 26. `.github/workflows/compiled-row-core.yml:42–60,85–88`, `tasks/test-topology/gates.ts:139–166` and `fidelity/home-protocols/README.md:97–102` cover both gates and sender roles. A separate private-leave description is stale. |

**5 CLOSED, 3 PARTIAL, 1 OPEN.**

### Wave 46 · All original findings

| Finding                                | Status  | Implementation and verification                                                                                                                                                                                                                         |
| -------------------------------------- | ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P0 #1 · Created root                   | CLOSED  | `7e4f5bef9f`, `directory/routing.rs:342–395`. Run 12, `spaces_directory.rs:750–897` resolves a distinct root, describes, subscribes, writes 42 and verifies restart and retry.                                                                          |
| P0 #2 · Administration                 | PARTIAL | `389677bf31`, `2f23317085`, `adb985bc31`. Run 12, `space_admin_wire.rs:125–179,226–518,1056–1171` covers save, invitation preview, redemption, withdrawal, branch and recovery. Mixed administrative replay remains incomplete under B.                 |
| P0 #3 · M9 effects                     | CLOSED  | `172d8aeb95`, `97bf0be06a`, `b5535b1560`. Run 13, `stock_effects.rs:776–804,820–885,1394–1439` interrupts the binary and verifies one logical delivery at a counting sink.                                                                              |
| P0 #4 · C.14 peers                     | CLOSED  | `dc62c36c26`, `7588adb42b`. Runs 14–15, `peers/host/scheduler.rs:159–210,344–405`, `stock_two_servers.rs:1305–1365` follows two remote spaces over ordinary subscriptions and reconnects.                                                               |
| P0 #5 · Rewrites and transition        | PARTIAL | `f84cfc1663`, `e067cc7ccf`, `1187c79761`. Runs 18–20, 28. `parity/parity.test.ts:81–126` runs mapped counterparts. `runtime/transition/REHEARSAL-REPORT.md:1–54` supplies no accepted real comparison.                                                  |
| P1 #1 · C.18 pending rows              | CLOSED  | `7e4f5bef9f`, `8775acf5c2`. Runs 9–10, `runtime/row-client/conformance/conformance.test.ts:206–245` tests 12/0/0, omissions and duplicates.                                                                                                             |
| P1 #2 · Directory contention           | CLOSED  | `264f8c462b`, `25b1483ea9`, `b5535b1560`. Run 17, `directory/create.rs:512–563`, `directory_scale.rs:148–315,718–872` checks concurrent recovery, parking and neighbor progress. Absolute budgets remain under G.                                       |
| P1 #3 · Sender role                    | CLOSED  | `7e4f5bef9f`, `adb985bc31`. Run 12, `server/src/describe/roles.rs:15–94`, `space_admin_wire.rs:1227–1384`. Sender delivers to shipped Home with owner offline and cannot record a space.                                                                |
| P1 #4 · Repeated leave IDs             | CLOSED  | `b234e818ab`, `1187c79761`. Run 20, `fidelity/home-protocols/protocols.ts:101–121` and `protocols.test.ts:313–394` verify stable retries, distinct cycles and delayed cleanup.                                                                          |
| P1 #5 · Marker inventory               | CLOSED  | `a265af6a9c`, `8775acf5c2`. Runs 3, 26. `tasks/check-ruling-markers.ts:32–61,79–129` and its test check repeated, malformed, stale, unknown, ruled and missing markers.                                                                                 |
| P1 #6 · Dependency direction and cycle | CLOSED  | `a265af6a9c`. Runs 1–2, 27. Drivers live in `runtime/row-client/integration/{fabrichat-browser,profile-smoke}.ts`. Shared inputs stay in `fidelity/fabrichat/conversation.ts`.                                                                          |
| P1 #7 · PLAN-5 exports                 | CLOSED  | `a265af6a9c`, `8775acf5c2`. Run 7, `base/pattern-language/src/mod.ts:6–8` separates dialog helpers. `base/pattern-language/test/table-parity.test.ts:146–175` executes Cargo's table printer.                                                           |
| P1 #8 · CORE-17 and M10.6              | OPEN    | `49dded25b8`, `d99cccd7a3`. Runs 16, 25. `.github/workflows/compiled-row-core.yml:100–119` enforces size. `two_servers.rs:1694–1758` checks a delay floor.                                                                                              |
| P2 #1 · SERVER-6 and shared encoder    | CLOSED  | `a265af6a9c`, `b234e818ab`. Runs 4, 20. `tasks/check-host-boundary.ts:26–29,48–50` covers both shell trees. `runtime/shell/src/row/join-link.ts:3,77–83` shares the encoder. `row-shell.test.ts:426–439` and `protocols.test.ts:222–225` pin its bytes. |

**11 CLOSED, 2 PARTIAL, 1 OPEN.**

## 3. Engineering seams and limits

### B · Ordered replay still has an exception

**Verified by inspection.**
[LIFE-23](../../specs/compiled-row-runtime/13-lifecycle-and-migration.md) requires
main-line replay in event order. The directory removes an instance from an
in-memory set immediately, records provisional acceptance, and queues its ID.
Saves and application events run inside the callback. The executor then commits
the branch discard and returns. Only then does the directory call `core.remove`,
which writes a separate administrative change and can still refuse. See
`directory/admin.rs:191–236` and
`exec/src/space_instance/admin.rs:1405–1414,1565–1628`. Thus a remove followed
by a save can give two ordered results while writing the save first.
`space_admin_wire.rs:448–498` checks two successes without inspecting durable
order.

**Inferred consequence.** A stop after discard can leave no branch to resume and
a removal still outstanding. The outer receipt is indexed after administration,
and the pending record here is specific to instantiate
(`directory/receipts.rs:203–230,264–276`). I did not inject this failure. Commit
each removal in replay order and retain recoverable progress and outcomes
through receipt publication. Test a remove, a save and application events with a
restart at each boundary. This finding concerns the mixed administrative path,
independent of A's verified recovery.

**What closed.** `directory/application/event.rs:579–623,943–1068` records
unsent effects in the overlay and readmits application inputs with a separate
merge key. Runs 12–13 show base plus overlay, isolated receipts, restart before
merge, owner rebind, **handler refusal → commit → handler refusal**, same
replies on resend and three final items after rebinding back. The effect test
finds one branch payload and no ready main request. Merge either dispatches and
settles it or reports policy refusal after the grant changes.

`verify/src/upgrade.rs:149–162` checks the template view, template and backing
query export reservations separately. Run 12 rejects damage to each one. The
signed save of `patterns-row/system/home-protocols/main.tsx` returns revision 1,
the exact shipped `root.lock` and a plan hash matching description. The owner
disconnects. A sender calls `deliverOffer`, receives a refusal for
`recordSpace`, and the returning owner sees summary 1 and records a space. The
test checks stored fields, owner isolation, rebind and restart. This closes the
gap left by the inline Inbox test.

### C · All three writers activate compiled demand

`server/src/main.rs:153–188,206–210,247–249` validates loopback and development
origins before resolving static assets (`1ccd8ea82a`). The registry selects pool
or creation directory in `server/src/config.rs:156–178`. Single and pool use
`server/src/runtime/browser.rs:898–950` and
`server/src/exec_core/outbox.rs:675–781`. The directory activates live main
subscriptions in `directory/routing.rs:363–389`. Its repeatable per-space site
uses the installer's authority, caller parameters and one public record
(`directory/application/demand.rs:40–104,129–209`).

| Stock mode, run 13 | Interrupted ordinary event                                          | Compiled TSX `embed`                                                                                                                            |
| ------------------ | ------------------------------------------------------------------- | ----------------------------------------------------------------------------------------------------------------------------------------------- |
| Single             | SIGKILL and reopen, stable delivery key                             | No request before subscribe. Equal inputs share work, different inputs split. Kill and retry settle without a viewer.                           |
| Configured pool    | SIGKILL, recovery before reconnect, receiver update and parking     | Equal inputs coalesce, viewers disconnect, the result settles and the writer parks. No kill during this demand.                                 |
| Signed directory   | SIGKILL, one logical delivery, receiver row and unaffected neighbor | Live positions 0 → 1 → 2. A separate kill run recovers at 2 with two attempts and one key. Equal input reuses 2. Different input reaches 3 → 4. |

`stock_effects.rs:683–689,888–959,1000–1038,1072–1149,1512–1599` kills and reaps
the child on drop. The test subscribes directly to the compiler's demand view
with an encoded tuple. Directory provisioning writes membership and the grant to
a stopped store. The single and directory checks find one row, two applied
batches, an empty outbox and response `done`. A cooperating sink deduplicates
attempts. To qualify the full matrix, interrupt pooled compiled demand in flight
too. Browser-originated demand, online provisioning and useful embedding or
search results require separate evidence.

### D · Indexed work is bounded for this query

`peers/host/scheduler.rs:508–578,638–651,744–778` binds direct caller arguments
with one parameter set per input. `peers/host/live.rs:211–315` accepts a
configured root and a strict public single scan with an ordered index prefix. It
rejects more than 65,536 matching rows. `live.rs:398–457` shares a position poll
every 25 ms and rereads the projection on advance. **O(1) applies to idle work
versus unrelated rows at fixed schema and partition count.**
`store/src/image/sqlite.rs:17–38` enumerates partitions. A commit still costs a
projection read.

Run 15 launches two stock processes with a seeded, hand-built plan. At both 100
and 10,000 rows the warmed stage read decoded two rows, returned two records and
transferred **6,090 bytes**. The separate live subscription decoded 2 initially,
2 after a nonmatch and 3 after a match, observed two pushes and added one row to
the client. The proxy count and timing cover the stage read only
(`stock_two_servers.rs:1136–1214`).

`peers/host.rs:550–606,1034` caps workers at eight per connection and 16 shared.
`stock_two_servers.rs:1218–1365` verifies another source progresses past 17
same-source requests behind a wake. It checks two projections, release, ID reuse
and restart across two remote spaces. It does not measure eight simultaneous
workers or compile a TSX union end to end.

**Release failure, verified three times.** In run 15,
`stock_servers_push_down_reconnect_and_revoke_a_grant` failed at
`stock_two_servers.rs:251` on the child exit status after SIGTERM. All three
invocations passed the other four tests, including indexed pushdown and the
two-source subscription. The focused case passed in run 34. The third standard
run failed the same way with no other audit jobs running. The full suite passed
with backtraces enabled (35) and when serialized (36). Neither diagnostic
establishes the cause or fixes it. The shutdown failure remains unresolved. The
failing assertion prints no exit code or signal. Record the child role and exit
status at each stop and check whether the readiness announcement precedes
registration of the termination handler (`peers/host.rs:1269`,
`server/src/main.rs:251–286`). A startup race is a hypothesis.

| Release stage read         | 100 rows (µs) | 10,000 rows (µs) | Pushdown result |
| -------------------------- | ------------: | ---------------: | --------------- |
| First                      |         2,951 |            2,601 | PASS            |
| Second                     |         2,063 |            1,739 | PASS            |
| Third, no other audit jobs |         2,968 |            3,196 | PASS            |
| Backtrace enabled          |         2,448 |            3,108 | PASS            |
| Serial tests               |         2,147 |            2,321 | PASS            |

### E · Strict mode works on fixtures

`runtime/transition/rehearsal.ts:355–414` now checks the actual counts of topics
and comments separately with `--require-actual-carry`. One explicitly named kind
can be empty. Actual differences still fail. Run 18 observes exit 1 for
synthetic-only, exit 1 for one topic and no comments, and exit 0 for the same
topic with `--allow-empty-kind comments`. The check is opt-in. A positive count
for a kind does not account for every omission. Review skips including detached
arguments and replies (`src/topic-inventory.ts:86–99,142–165` under
`runtime/transition/`).

- `runtime/transition/src/native.ts:27–40` compiles
  `patterns-row/apps/topics/ui.tsx`. The map splits UTF-16 and the verifier
  rejoins the projected parts (`src/maps.ts:57–99`,
  `src/verify.ts:38–50,157–188`). In `test/transition.test.ts:482–522` a split
  surrogate in a 32,769-unit comment gives owner/member/outsider **12/12/3
  matches, zero differences**.
- `test/rehearsal.test.ts:251–300` carries a 65,537-unit topic and one comment.
  It records one limited topic and one missing parent. The 7/7/2 matches coexist
  with **one text difference each for owner and member** from the short trimmed
  comment (`ui.tsx:207`). Detecting this difference is part of the test.
- The [Estuary record](https://github.com/commonfabric/labs/blob/3d7060ff52f3ecc9a248a0764c911d9e45aa80d9/runtime/transition/REHEARSAL-REPORT.md) decoded
  159,813 heads on one copy, with no current ACL and missing source labels on
  220 Topic arguments and 289 comments. Zero real writes or comparisons. The
  separate 509 synthetic commits cannot establish production parity. LIFE-34
  excludes unlabeled values. Selecting eligible data and approving omissions are
  owner work. Producing the every-space browser comparison is still operational
  work.

### F, H and I · Live surfaces versus parity

Run 28 counts 439 map entries, including templates and fixtures. **84 covered
(19.1%), 355 proposed drops.** Covered/dropped by map are FabriChat 43/225,
Topics 20/65, Home 14/34 and Lunch Poll 7/31. Run 19 executes six traces on two
routes and does not execute the 439 entries as original tests. The room trace
exposes catalog and selection keys for two actors, switches between `garden` and
`Greenhouse` under identical headings and reloads
(`parity/test/scenarios.ts:861–901,1679–1717`). This closes the title-only
assertion. Confirm that a key within one catalog preserves the intended identity
in `patterns/integration/fabrichat-created-room-multi-runtime.test.ts:114–149`,
which compares returned and stored addresses. The rendered parity route uses
`runtime/row-client/integration/parity-dom.ts`. LIFE-40 requires browser
controls for each retained counterpart.

Run 20 exercises different boundaries.

- **C.12** `runtime/cli/lib/row/live-admin.test.ts:193–234,257–360` runs the CLI
  against a signed directory, recovers an interrupted call once, clears the
  journal and matches fetched source and lock.
- **C.15** `runtime/shell/test/row-shell-browser.test.ts:94–242` drives Chrome
  through linked-device join, Wasm rendering, three clicks from 1 to 4 and
  reload at position +3. A recorder stands in for linking. Root navigation is
  separate, and `row-shell-directory.ts:131–153` replaces the directory with
  single-space serving of the same SQLite file for executable dictionaries. Test
  continuous join through first render in the selected deployment.
  Required-update coverage uses a substitute page.
- **C.16**
  `runtime/cf-harness/src/row-adapter/live-delegation.test.ts:256–282,379–383,494–530`
  exercises seven model turns, six calls and one surviving branch after a
  refused deletion. The server is real. The model and sandbox are scripted.
- **C.17 / SHARE-18** `runtime/shell/src/row/leave.ts:141–168,210–292` uses two
  dedicated authenticated sessions for one principal. Both step IDs derive from
  the space and the full Home row ID. Shipped Home replaces the row on rejoin
  and deletes only the matching occurrence (`main.tsx:44–64`). In
  `row-shell-live.test.ts:665–834` the first device sees the target commit and
  loses the Home connection. Both native servers restart, one directory and one
  configured Home. A fresh delegate derives the same ID. With Everyone access
  the receipt matches. On the private target both resolution and the correlated
  retry return not found. The adapter treats absence as settled and finishes
  cleanup. The private receipt stays hidden. The test checks a wrong instance, a
  no-op repeat and a different ID on regrant. Delayed cleanup after rejoin is
  exercised in the fixture. I found no shell UI invocation of `leaveRowSpace`
  beyond the live test.
- **Documentation correction needed.**
  `fidelity/home-protocols/README.md:64–72,90–95` says loss of access preserves
  Home and describes only receipt replay. Update it to describe the private
  absence case and the full-authority precondition. A refusal alone is
  insufficient.

**C.18** `runtime/row-client/conformance/matrix.ts:786–811,917–920` checks the
exact multiset. `runner.ts:29–42` propagates non-passes. Runs 9 and 10 verify
connect, resolve, describe, read, follow, call, outcome-recovery,
restart-and-generation, surface-adapters, create, invite-and-redeem and
delegation, plus RowDriver, cf-harness and cf. The same delegation fixture also
runs under Rust. The native declaration check in run 7 actually executed with
Cargo permission. Restricted lanes can skip it.

### G · Release gates and scale measurements

**CORE-17.** Run 25 used Binaryen 132.0.0. ABI validation passed before
enforcement exited 1. Cargo, deduplication and final layout produced 1,174,978 /
426,435, 1,031,742 / 402,779 and 1,007,012 / **383,332** raw / gzip bytes
respectively. That is **133,332 gzip bytes over 250,000**. An owner hold leaves
the job red. The engineering route is to reduce startup bytes and rerun the
check. Any budget revision needs a formal decision based on cold-open data under
[CORE-17](../../specs/compiled-row-runtime/04-core-execution.md).

**M10.6.** Run 16 used two test processes, a hand-built plan and nine repeats
per cell. No SQLite flags were supplied. All times are reported medians in
microseconds. At each RTT the proxy saw 20 requests and 20 replies in one wave,
peak 20 over the repeats, 124,480 bytes per fanout, 6,224 per single pair and
21,416 separate handshake bytes. Each single read decoded and returned two rows.

| Run    | RTT (ms) | Fanout | 100 rows | Source compute | 10,000 rows | Source compute |
| ------ | -------: | -----: | -------: | -------------: | ----------: | -------------: |
| First  |        0 |  2,670 |      348 |            233 |         347 |            233 |
| First  |       20 | 22,475 |   20,831 |            487 |      20,602 |            387 |
| First  |       50 | 52,585 |   50,863 |            545 |      50,891 |            512 |
| Repeat |        0 |  2,975 |      721 |            472 |         771 |            514 |
| Repeat |       20 | 23,461 |   21,112 |            652 |      21,339 |            668 |
| Repeat |       50 | 53,266 |   51,126 |            670 |      51,148 |            624 |

`two_servers.rs:692–706,1180–1209,1694–1758` reuses a prepared batch with 19
small sources and one large one. It asserts elapsed time at least the injected
delay, with no upper latency assertion. Even a result under 55 ms falls short of
[M10.6](../../plans/compiled-row-runtime/m10-two-servers.md) qualification. Run the
stock binaries with calibrated RTT, matched floors and one-server M6 controls.
Report first, changed and new-viewer reads at both sizes and separate compute
from delay. At 50 ms RTT, require 55/90 ms median/p95 for cold views and 70/130
ms for disk starts.
[TGT-1, 6 and 7](../../specs/compiled-row-runtime/01-targets-and-measurement.md)
require fresh work, at least 30 samples for a median and 300 for p95.

**Two different 100-space tests.** Run 32, `directory_scale.rs:628–698`, times
subscribe through first reply **after connecting to one space**. Three passes
over 100 spaces give 300 sequential samples with intervening writes and parking.
The release guard is 40/100 ms. The measured median/p95 was **18.633/24.515
ms**. RSS went from 10,624 to 20,768 KiB, a process delta of 10,144 KiB or
101.44 KiB per space. This includes retained process allocations. The plan is
hand-built, the OS page cache uncontrolled and the process reused within the
sample set. The repeat measured **18.054/23.219 ms**, RSS 10,624 → 20,480 KiB
(+9,856 KiB or 98.56 KiB per space). Both passed the test guard.

The [target table](../../specs/compiled-row-runtime/01-targets-and-measurement.md)
at lines 79 and 87–88 assigns **15/40 ms** to waking one space and **40/100 ms**
to reading summaries and labels from **all 100 in parallel**. Both single-wake
medians exceed 15 ms. The endpoints and cold-start conditions differ, so the
suite's green assertion cannot certify either target.

Run 33, `many_spaces.rs:223–246,338–436` (`fe5d1952d9`), times the 100-summary
burst. It checks row IDs, fields, labels and field labels using a fixture core
over parked SQLite stores and 16 workers. After one warm-up per arm, 30
sequential bursts had a 958.001 ms median. The 300 parallel bursts measured
**638.483 ms median and 843.955 ms p95**, about **16.0× and 8.4×** the 40/100 ms
budgets. The test passes on correct results and worker overlap without enforcing
either ceiling. This measures the in-process shared scheduler. The signed
directory's 100-concurrent-wake test checks correctness without a burst latency
limit.

The [Gate A record](../compiled-row-gate-a-record.md) reports 13 of 19
probes over at least one budget and 14 targets without pairs in its own run.
Those are historical measurements. No command here regenerates the paired record
or establishes [Gate A](../../plans/compiled-row-runtime/m6-many-spaces.md) for
this commit.

**Directory contention.** Run 17, debug, shared machine,
`directory_scale.rs:148–315,415–455,718–872`. Open stores/data descriptors fell
from 25/375 and 100/1,500 to 0/0. Eight recoveries overlapped during the 100
concurrent wakes. Histories and receipts survived. With a neighbor stalled,
commit took 162.032375 ms and receipt read 1.9425 ms. Two-space idle/hot p95 was
414.710208/706.301667 ms for commit and 630.875/832.417 µs for receipt.

The hand-built 93-space case recorded 21 counted full-fuel events and 10 hot
commits with receipts. For each of 92 neighbors it took 20 samples per arm.

| Pooled operation (µs) | Idle median | Loaded median |  Idle p95 | Loaded p95 | Worst neighbor p95 ratio |
| --------------------- | ----------: | ------------: | --------: | ---------: | -----------------------: |
| Commit                |   1,181,753 |     1,033,701 | 3,189,475 |  2,020,650 |       1.2399654414515182 |
| Receipt               |     922,393 |       801,528 | 3,066,270 |  1,789,028 |       1.3450042180323194 |

Both worst ratios pass 4× despite second-scale absolute latencies. This debug
run cannot qualify per-neighbor p95. The separate 300-sample-per-neighbor
release contention arm was not run. T-SERVER-2 also calls for a migration arm.

## 4. Five owner decisions before M12

All five require an explicit record. The
[M12 plan](../../plans/compiled-row-runtime/m12-cutover.md) reserves the switch for
a separate decision after the final comparison.

| Decision                          | Evidence or action required                                                                                                                                                                                                                                                                                                                                                                |
| --------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ |
| 1 · Freeze scope                  | Name every carried pattern, kind, member, binding, ACL and deployment mode, including Home, M9 connectors and M10 views. Under LIFE-34 omit unlabeled values, obtain eligible sources or settle a specification change first.                                                                                                                                                              |
| 2 · Settle rulings                | Rule on or explicitly accept as built each of the 53 marked requirements under D19. Resolve applicable Q1–Q23 in `8fb0510d0e50:docs/specs/compiled-row-runtime/decisions.md:91–120`, including social identity, Home, external services, defaults and missing bindings. The inventory gate grants no approvals.                                                                            |
| 3 · Approve behavior and budgets  | Reinstate or approve each of 355 proposed drops. Review room identity, trimming and remaining differences. Require browser parity and closure of relevant engineering issues, qualifying measurements and a resolution of CORE-17. A hold cannot waive the enforced check.                                                                                                                 |
| 4 · Accept M12.1 and verify M12.2 | Require fresh copies of every space after final map or rewrite changes, per-kind omissions, per-member browser comparisons and real-data targets. Accept the last report. Confirm the closed deployment, monitoring, visible work counters and a successful backup restore.                                                                                                                |
| 5 · Authorize M12.3               | Stop admission everywhere, drain and sync. Transition fresh copies with only the transition principal admitted. Rerun comparison and decide before opening. On rejection discard the target and resume the originals. After opening archive the originals unwritten for the agreed period and repair forward. Confirm documentation, phased removal and archival separately under M12.4–6. |

## 5. Exact verification command log

**23 of the 24 listed suite and gate commands passed on first execution.** Run
15 failed. The requested release single-wake check (32) passed its own guard.
The additional CORE-17 enforcement check (25) failed. All observations are local
to the audited source. PASS means exit 0. Tests had zero failures and zero
ignored unless indicated. Steps are nested. Repeats use the exact command
printed once below.

Commands ran from the checkout root on macOS arm64, Apple M5 Max, Deno 2.9.8 and
Cargo 1.93.0. Jobs overlapped on a shared machine. Runs 15, 16 and 32 also have
repeats with no other audit jobs running. These are diagnostics, outside the
formal TGT-10–12 release record. Section 3 gives the measurements, workload
shapes and limits. Numbers group related checks.

```sh
export CARGO_TARGET_DIR="$PWD/runtime/core/target" NO_COLOR=1
unset LIBSQLITE3_FLAGS

# 1 PASS · Production imports follow layout order. Deno warned of 12 ignored npm build scripts.
deno task check-dependency-direction

# 2 PASS · Zero new cycles, two allowlisted.
deno task check-package-cycles

# 3 PASS · 146 markers, 53 requirements, 44 files, zero errors.
deno task check-ruling-markers

# 4 PASS · 480 files in 14 source trees.
deno task check-host-boundary

# 5 PASS · Specs 239fc839, 25 manifest rows, 2 kernel files, 679 citations in 95 files.
deno task check-cfc-correspondence

# 6 PASS · 6 entries, 18 plans (1 + 1 + 1 + 9 + 1 + 5).
deno task check-row-patterns

# 7 PASS · 1 test, 1 native step.
deno test -A --frozen base/pattern-language/test/table-parity.test.ts

# 8 PASS · 627 paths, 63/63 package groups.
deno task check

# 9 PASS · 114 messages, 156 addresses, 80 delegations, 20 identity vectors, 12 live contracts and 3 adapters.
deno run -A --frozen runtime/row-client/conformance/runner.ts

# 10 PASS · 1 test, 3 steps. Live 12 passed, 0 failed, 0 pending.
deno test -A --frozen runtime/row-client/conformance/conformance.test.ts

# 11 PASS · 149 tests (70 unit, 57 static derivations, 10 succession, 12 upgrade), 0 doctests.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-verify

# 12 PASS · spaces_directory 12, space_admin_wire 10.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test spaces_directory --test space_admin_wire

# 13 PASS · stock_effects 17, dev_origins 4, effects_outbox 39, connectors_http_model 10.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_effects --test dev_origins --test effects_outbox --test connectors_http_model

# 14 PASS · stock_two_servers 5, two_servers 19. One ignored peer_node entry launched by its parent.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_two_servers --test two_servers

# 15 FAIL · Exit 101 in all three runs. 4 passed, 1 failed each (35.67, 2.70 and 3.07 s).
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_two_servers -- --nocapture

# 16 PASS · 1 passed, 19 filtered, 41.41 s. Repeat passed, 1 passed, 19 filtered, 5.43 s.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test two_servers m10_6 -- --nocapture

# 17 PASS · 8 tests, 128.09 s. RUST_TEST_NOCAPTURE=1 for this command only.
cargo test --locked --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test directory_scale

# 18 PASS · 2 tests, 12 steps (5 transition, 7 rehearsal).
deno test -A --frozen runtime/transition/test/transition.test.ts runtime/transition/test/rehearsal.test.ts

# 19 PASS · 1 test, 8 steps including all four rewrites.
deno test -A --frozen base/pattern-language/parity/parity.test.ts

# 20 PASS · 6 tests, 21 steps (CLI 1, Chrome 1, live shell 3, shell 8, harness 2, Home 6). Home verified 7 queries, 5 handlers, 3 templates.
deno test -A --frozen runtime/cli/lib/row/live-admin.test.ts runtime/shell/test/row-shell-browser.test.ts runtime/shell/test/row-shell-live.test.ts runtime/shell/test/row-shell.test.ts runtime/cf-harness/src/row-adapter/live-delegation.test.ts base/pattern-language/fidelity/home-protocols/protocols.test.ts

# 21 PASS · No formatting diff.
cargo fmt --manifest-path runtime/core/Cargo.toml --all --check

# 22 PASS · Native workspace, zero warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --workspace --all-targets -- -D warnings

# 23 PASS · Wasm workspace, zero warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --workspace --target wasm32-unknown-unknown --all-targets -- -D warnings

# 24 PASS · Wasm ABI without default features, zero warnings.
cargo clippy --locked --manifest-path runtime/core/Cargo.toml --package commonfabric-core-abi --no-default-features --target wasm32-unknown-unknown --all-targets -- -D warnings

# 25 FAIL · Exit 1 after ABI validation. CORE-17 exceeded by 133,332 gzip bytes.
( cd runtime/core && work=$(mktemp -d) && npm install --offline --ignore-scripts --no-save --prefix "$work" binaryen@132.0.0 && PATH="$work/node_modules/.bin:$PATH" bash wasm/build-browser.sh "$work/browser.wasm" && ./check-wasm-size.sh --enforce --browser-abi "$work/browser.wasm" )

# 26 PASS · 1 test, 5 steps.
deno test -A --frozen tasks/check-ruling-markers.test.ts

# 27 PASS · Zero unused entries, 1 allowlisted exception.
deno task check-unused-deps

# 28 PASS · 439 entries, 84 covered, 355 dropped. Per-map breakdown in section 3.
deno eval --frozen 'for (const name of ["fabrichat","topics","home","lunch-poll"]) { const { decisions } = await import("./base/pattern-language/parity/"+name+".ts"); console.log(name,decisions.length,decisions.filter(d=>d.status==="covered").length,decisions.filter(d=>d.status==="dropped").length) }'

# 29 PASS · 11,406 files.
deno fmt --check

# 30 PASS · 10,221 files.
deno lint

# 31 PASS · 1 Markdown file checked independently of repository exclusions.
deno fmt --no-config --check docs/development/compiled-row-audit-wave55.md

# 32 PASS · 1 passed, 8 filtered, 28.95 s. The child repeats the test name. Repeat passed in 28.90 s.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test directory_scale single_wake_among_a_hundred_parked_spaces -- --nocapture

# 33 PASS · 1 passed, 14 filtered, 600.51 s. Measured burst latency exceeds both budgets.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test many_spaces one_hundred_parked_sqlite_summaries -- --nocapture

# 34 PASS · 1 passed, 4 filtered, 2.26 s. Focused release diagnostic.
RUST_BACKTRACE=1 cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_two_servers stock_servers_push_down_reconnect_and_revoke_a_grant -- --exact --nocapture

# 35 PASS · 5 passed, 2.95 s. Full release suite with backtrace enabled.
RUST_BACKTRACE=1 cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_two_servers -- --nocapture

# 36 PASS · 5 passed, 4.18 s. Full release suite with test cases serialized.
cargo test --locked --release --manifest-path runtime/core/Cargo.toml -p commonfabric-core-server --test stock_two_servers -- --nocapture --test-threads=1
```
