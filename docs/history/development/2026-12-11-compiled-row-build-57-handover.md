---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Handed the running Build 57 demo, its verification and the unmerged language work to the next implementer."
---

# Compiled row runtime · Build 57 handover

Start on `codex/10481-implementation` in `commonfabric/labs`.
[Implementation PR #10499](https://github.com/commonfabric/labs/pull/10499)
targets the fork of [proposal #10481](https://github.com/commonfabric/labs/pull/10481).
The [deployed code commit](https://github.com/commonfabric/labs/commit/bb164e67bc86721cfeb214a5297e0fc37a59114a)
was built from Git tree `94f2643e8e3fd0d5424e7843363cc65fe9ea3851`.
The operator verified release manifest SHA-256
`6c257cb2e8b922f32e5ec7edb24d57d5174d8d1c357f9c42f642c073bfd77679`.

**Start with the stateful Item patch.** The owner prioritizes features authors can
use and measured performance. Keep all four demos playable and remove app-specific
host branches as the language replaces them. Treat remaining access-change and
upgrade permutations as follow-ups unless they block correct ordinary use.
The tracker has the story and omissions for each package. Of 111 packages,
23 were demonstrated, 80 partial, two open and six awaiting outside input.
[Live progress and host inventory](https://bernis-macbook-pro.saga-castor.ts.net:17363/implementation)
· [Milestones and acceptance gates](../../plans/compiled-row-runtime/README.md)
· [Fork priorities](../../plans/compiled-row-runtime/fork-status.md)

## Try the release

| Open on the tailnet | What to try |
| --- | --- |
| [Lunch Poll](https://bernis-macbook-pro.saga-castor.ts.net:17363/default/row-id-6c756e63685f706f6c6c) | Join, select a mark beside a restaurant and watch its tally settle. |
| [FabriChat](https://bernis-macbook-pro.saga-castor.ts.net:17363/default/fabrichat) | Resume the main-room draft from another tab with the same login, send it, then reply in the thread. |
| [Topics](https://bernis-macbook-pro.saga-castor.ts.net:17363/default/topics) and [Home](https://bernis-macbook-pro.saga-castor.ts.net:17363/default/home) | Navigate directly to a numbered topic on the imported board, or open a room from Home. |
| [Quality sampling](https://bernis-macbook-pro.saga-castor.ts.net:17363/default/quality-sampling) | Draw two numbers. A new click creates an event. Redelivering the same event after restart returns its recorded result. |
| [Delivery estimate](https://bernis-macbook-pro.saga-castor.ts.net:17363/default/delivery-estimate) | Compute the priority range for North dock. The handler uses nested conditionals, reassignment and an immutable copy of the first endpoint. |
| [UTF-16 labels](https://bernis-macbook-pro.saga-castor.ts.net:17363/default/utf16-labels) | Choose **Join code units** to recover `A🛶B𐐷` after splitting, trimming and joining. |

The shared database carries the three sample installations. A fresh package
starts with the four catalog apps. To reproduce a sample from the checkout
root, build a disposable release and start its private operator on a spare port.

```sh
trial=$(mktemp -d /tmp/row57.XXXXXX)
./runtime/core/server/run-local.sh --package-release "$trial/release"
CF_ROW_RELEASE="$trial/release" "$trial/release/commonfabric-row-server" \
  "$trial/rows.sqlite" 0 --operator-dir "$trial/op"
```

In a second shell, set `trial` to that directory and run the installer. Open
`/default/quality-sampling` on the port printed by the host. Follow the same
recipe for `delivery-estimate`. The source and field lock for `utf16-labels`
live under `base/pattern-compiler/test/fixtures/`. On a fresh checkout use the
pinned Deno and Rust versions and install the Playwright browser as in CI.
[Build and test workflow](../../../.github/workflows/compiled-row-core.yml)
· [Server and operator reference](../../../runtime/core/server/README.md)

```sh
python3 runtime/core/server/install-pattern.py --operator-dir "$trial/op" \
  --id quality-sampling --title 'Quality sampling' \
  row-patterns/samples/quality-sampling.tsx row-patterns/samples/quality-sampling.lock.json
```

## Resume the unmerged work

The operator kept a portable `follow-ups.zip` and its individual patch checksums
under `../run-10481/compiled/build-57-handover/` relative to the implementation
checkout. The archive SHA-256 is
`a61ef469d5dd9cbdcd5392f8f8773ceef7d41964b912ba9322a7f69238f6f207`.
Copy the ZIP to the next machine if necessary. Extract it outside the checkout
and check `shasum -a 256 -c SHA256SUMS` there. Apply each patch with
`git apply --check` first. Each of the first three was tested separately against
the Build 57 baseline. All four applied in the order below in a disposable Git
index at the frozen tree. The combined build still needs compilation, installed
tests and measurement.

| Order | Patch in the ZIP | Evidence and next acceptance check |
| --- | --- | --- |
| 1 | `crr10481-session-items-57.patch` | An imported Item pattern can own a Boolean `PerSession` flag and toggle it through a row-bound button. Isolated packaged Chromium covered reorder, hide/show, reload, two tabs with the same login, and issuer visibility. Local clicks made zero POSTs and downloaded zero Wasm. Public flags can survive a same-tab reload. Restricted flags stay in document memory. Rerun `runtime/core/server/tests/session_items.py` against the combined package. |
| 2 | `compound-and-guarded-locals.patch` | Extends the shipped scalar `=` subset with string and numeric `+=` and conditional row writes interleaved with local updates. The Load checkpoint fixture verified reads of staged writes, rollback on refusal and replay after reopen. Run its installed `handler_local_writes.py` test and recheck the existing Delivery estimate artifact. |
| 3 | `crr-row-utf16-58-borrowed-operands.patch` | Borrows trim and comparison operands to reduce the ordinary-text cost introduced by UTF-16 support. In one paired run, 128 ASCII labels improved from 123.77 to 102.30 µs median. A separate comparison was still 3.7% slower than the pre-UTF-16 baseline. Repeat the matched benchmark, ABI replay and gzip guard on the combined tree. |
| 4 | `lang-53-implicit-keys-incomplete.patch` | Depends on the Item patch. It infers JSX keys for identity-preserving projections. One compiler test still assumed an explicit key in its input rewrite. Fix the fixture, retain rejection of fabricated keys, and verify a durable item verb still invokes the same row after reorder. |

After these patches, a promising original-source case is a read-only accumulator
over ordered rows, such as Topics taking the latest activity timestamp. Check
the original's empty-input, ordering and numerical behavior against the
aggregate operators before choosing its lowering. The compiler accepted **47/47**
authored samples and demos under `row-patterns` and **0/477** unchanged original
modules. Use the unchanged census and a separate plain-TypeScript oracle to
tell whether a new capability closes an original-source gap.
[Build 57 language decisions](2026-12-11-compiled-row-handler-sampling-and-local-values.md)
· [Original census and limitations](2026-12-11-compiled-row-tab-drafts-and-item-opens.md)
· [Authoring and lowering](../../../base/pattern-compiler/README.md)

## What still lives in the host

All four current screens use the generic renderer. All four apps still have
workload-specific code when compatibility for populated stores is included.

| App | Work to remove or generalize |
| --- | --- |
| Lunch Poll | Ballot import, carried-vote provenance and older timezone handling. |
| FabriChat | Older display and reply checks. The room service still supplies admission and membership. Thread replies and edit drafts stay browser-local. |
| Topics | Snapshot import and support for older installed revisions. The current detail URL uses the authored projection and the search path uses indexed activity. |
| Home | Older directory bindings still dispatch by name. Current room creation and membership use the shared room service. |

Use a second, independently named pattern to prove a replacement. Where data
already exists, include a populated reopen. The four per-app audits explain
the remaining original behaviors. For FabriChat, trusted UI is specified in
CFC §3.8 and compiled module 09. Sending and replying still use ordinary
admission. Gesture assurance, client label checks and guest frames have open
rulings. [App parity audits](../../../row-patterns/PARITY.md)
· [FabriChat authority audit](../../../row-patterns/FABRICHAT-PARITY.md)
· [Compiled specifications](../../specs/compiled-row-runtime/README.md)

The outside gates cover the reference machine, trust in static flow derivations
(M7.7), derived-effect labels and timing (D14), and the team operator's
production acceptance, cutover and retirement. Gate A also needs comparable
durability and performance measurements on the designated hardware. The local
eager Wasm guard is provisional. Build 57 uses **249,287 of 250,000 bytes**
gzip, with 102,009 bytes for search and 171,797 for extended text on demand.
Continue local capabilities while recording these decisions in the tracker.
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md)

## Operate and verify

The operator checkout is `/Users/berni/.codex/worktrees/5d87/labs`.
Its sibling `../run-10481/compiled/` contains the serving `interactive.sqlite`,
its matching `.restore.sqlite` journal and `releases/current-release.json`.
The release record names the frozen binary, tracker, manifest, PID and port.
Loopback serves the compiled host on 17363. The existing tailnet gateway serves
the public link above. The tracker must match the copy **inside the active
release**. An earlier preflight compared it with the advancing checkout and
stopped before shutdown.

The 2.679-second cutover preserved 8,545 logical rows, 4,222 archived topics and
their ranks, 61 sessions, 75 receipts, 75 event batches and two room bindings.
Twenty previously installed patterns remained and three empty samples were
added. A detached listener served the frozen tracker on loopback and Tailscale.
A read-only browser opened the current app screens and a numbered topic. A
copy accepted a Lunch Poll vote, suppressed duplicate delivery and settled
prediction with the focused card in place. A separate copy preserved the
sampler's seed and receipt across restore and replay.

The owner-only `pre-build-57/` directory holds the stopped predecessor database
and journal, checksums, and a restart operator. Its default invocation checks
the active Build 57 service. Its README explains starting a stopped listener
and refreshing the release record. The predecessor pair is a rollback point.
Preserve any subsequent accepted writes and the matching journal during
recovery.

```sh
python3 ../run-10481/compiled/pre-build-57/restart-build-57.py
deno task check-row-patterns
python3 runtime/row-client/update-progress.py --check
```

For changes to handler or expression semantics, rerun the compiler suite, the
JavaScript/native/optimized-Wasm comparison, ABI vectors, installed-pattern
tests and packaged Chromium checks in the compiled-row workflow. At this
handover, all 33 authored fixtures, 91 prepared calls and 180 operation vectors
passed. Repository formatting, lint and type checks passed. The bounded
`deno task test-gap` run passed 389 checks in 291.3 seconds across the five
selected units. The complete selection and exclusions are in
`build-57-handover/wrap57-test-gap.log` on the operator machine.
Update `runtime/row-client/update-progress.py` and the user stories in
`implementation.html` when a capability becomes usable. Record the exact source
tree, package manifest and previous release before the next shared cutover.
