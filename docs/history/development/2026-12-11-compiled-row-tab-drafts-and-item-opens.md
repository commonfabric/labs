---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the Build 52 scope, navigation, and authoring checks."
---

# Tab-local drafts, direct item opens and compiler diagnostics

Two tabs with the same session cookie saved different drafts. Reloading one
reset its draft and left the other open with its text. Chromium observed no
mutation requests or request bodies during the edits. After reopening the
SQLite store it had zero draft rows and zero draft receipts. The installed
artifact carries a verified tab plan with ordinary scalar reads and writes.
Every host event path receives a plan with no tab mutation. The client and
server check the same compiled plan. The server can evaluate the empty
snapshot for the authenticated first frame. The worker owns subsequent edits.
The sample's tab plan adds 737 uncompressed JSON bytes to the descriptor.

This qualifies direct local actions on String, Boolean and Integer fields with
literal defaults and a plain template. CLIENT-52 to CLIENT-55 also require
combining local and durable changes, including restoration after a refused
send. The workload proof did not cover that behavior. Reload intentionally
starts a new tab-local session.

An existing session opening a canonical numeric item address received the
item in its initial HTML document. The host resolved the startup catalog's
declared route and passed the same authenticated actor and key to the ordinary
first-frame read. The single-space and named-space browser tests covered
existing and missing items, direct reload and back navigation. A short
named-space alias outside its cookie path still requires a scoped fetch.
Anonymous requests still negotiate a session. Scope and selected key must agree
before the browser can use an embedded frame.

On three disposable copies of the same 4,222-topic store, Chromium opened
topic 2884 eight times after one warm-up per build. With 50 ms emulated
network latency, the median time from navigation to the article heading was
185.45 ms on Build 51, 185.20 ms with the item embedded, and 128.55 ms with
the item embedded and its renderer preloaded. The eight Build 51 opens each
fetched one extra first frame. Neither candidate fetched any. The renderer
preload was retained based on this comparison.

Topics lock revision 31 added issuer ownership and activity fields to its
selected-item declaration. The executable hash stayed identical. A separate
Repair Cards installation exercised the edit affordance, authorized rename,
observer update and refused foreign edit. A copied 4,222-topic store adopted
the new display with zero rewritten rows. The generic detail path now projects
its own activity and ownership. Captured authors have no local issuer mapping.
Topics-specific archive edit rules and Web-link writes remain.

A label fixture used charAt, charCodeAt, codePointAt, trimStart and trimEnd in
a handler and a row projection. A missing numeric code unit can be tested
with Number.isNaN, and a missing code point can use an explicit fallback.
Installed strings reject a lone surrogate at the durable JSON boundary.
A 147-byte prepared label event took 17.68 µs in the isolated measurement,
a 743-byte request took 29.82 µs and a 12,432-byte request took 251.38 µs.
The combined local build measured 248,807 gzip bytes for the default Wasm
and 522,613 bytes across all three profiles.

## Original source coverage

The compiler checked all 477 original modules. Zero passed unchanged. Of the
7,438 executable bodies, 2,237 contained at least one directly located
diagnostic. A body with no located error can still depend on an unresolved
import. Its acceptance remains unknown. The 42 purpose-authored playable and
sample entries passed their separate locked-source check.

Build 51's sibling scalar imports reduced the number of modules reporting an
unresolved import from 453 to 445. This run still found 993 unresolved-import
sites. The new pass used TypeScript library declarations to locate calls even
where another site failed a type check. A user-defined method with the same
name stayed distinct. The census reported 276 named constructs across 99
modules.

| Construct | Sites |
| --- | ---: |
| Date.now | 124 |
| Math.random | 43 |
| try | 40 |
| String.localeCompare | 31 |
| await | 16 |
| Date called as a clock | 12 |
| async | 10 |

The larger body-diagnostic count reflects additional source locations. Separate
accepted-body verdicts and the remaining PLAN-74 categories are open. The
command was `deno task -q compiled-row-census`.
[Per-module report](2026-12-11-compiled-row-language-diagnostics.json)

## Release verification findings

Build 51's Linux run found a stale history check after the Topics clock
migration. Parking tracked the retained executable by hash, so the new
declared activity window could reuse an image below the history floor. The fix
reads the window declaration. The 101-topic proof trimmed 130 batches, dropped
one parked image and performed one fresh preparation. Maintenance Ranking
exercised the same behavior with a separate pattern. An earlier Linux browser
test changed rooms and acted on the prior room’s form before the new room
subscribed. Waiting for the destination subscription and checking the posted
record passed three times against the unchanged Build 50 executable.

A separate machine and
production operational acceptance remain outside gates.

[Session fixture](../../../row-patterns/samples/tab-draft.tsx) ·
[Direct-document checks](../../../runtime/core/server/tests/first_document.py) ·
[Topics source](../../../row-patterns/playable/topics.tsx)
