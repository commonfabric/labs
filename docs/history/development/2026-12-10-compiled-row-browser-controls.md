---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Results of exercising the Home, room, and board workloads on the first implementation fork of Labs pull request 10481."
---

# Browser controls on the compiled row runtime fork

The [initial implementation record](2026-12-10-compiled-row-runtime-m0-start.md)
covers the origin of the fork, the Lunch Poll experiment and the M0 gate.
This follow-up records what happened when the other three workloads used
the actual shell, patterns and file-backed memory service. The workload
drivers use disposable synthetic spaces. Their reports distinguish the
rendered result from the conditions needed for an official comparison.

## Home

The first Home and an existing Home have different prerequisites. The
first run used a new identity and checked for the absence of its SQLite
file before navigation. Chromium then reached the enabled create-space
input and the driver found a 32,768-byte Home database. Independent
repetition produced the same visible endpoint. Login still occurred during
navigation. A file created by that point does not establish when its
contents reached stable media.

The existing-Home fixture created a named profile, seeded a space through
the runtime client method the UI invokes, and opened a fresh browser. An
initial UI-driven seed failed to produce the expected link. Moving
that operation to untimed setup preserved the production creation path.
Both runs reached the selectable seeded space. They verified the profile
afterward on the Profile tab. The joint profile-and-rooms first screen
specified in module 01 still needs an equivalent observation on this host.
The same server remained up after the seed. This precludes the cold-open
control even with a fresh browser.

The runner checked the serving loop, strict CFC and a real refusal for an
ungranted reader, and observed the Memory WebSocket upgrade through the
50 ms proxy. An initial route failure came from comparing an HTTP observer
address with a WebSocket address. A corrected observer saw the actual
upgrade. In the coordinator's repeat, navigation-to-action took 16,126.4 ms
and existing navigation-to-space took 2,263.7 ms. Each is one diagnostic
sample at one history size. [Home work package](https://github.com/commonfabric/labs/pull/10501).

## FabriChat

The first room fixture created 30 top-level messages and five replies through
the real application. Twelve identities supplied the memberships and author
badges. Before navigation, the Toolshed process still had the room's database,
WAL and shared-memory file open. The measured browser therefore lacked a
production-parked starting point.

The browser found the 30 top-level message bodies in the document. The latest
message and the composer were both below the visible viewport. A separate
untimed check used the existing successful interaction selectors. In a
768-pixel viewport the latest row began at y=4,734 and the composer at y=4,900.
The input and send button were enabled. Scrolling to them and sending a real
message succeeded. This distinguishes a usable composer elsewhere on the
page from an interactive first screen. The runner withheld the timing when
the first-screen assertion failed.

The larger fixture used 120 messages and five replies. Independently
reopening it on the combined checkout confirmed that the proxy route was
valid, all 120 real message rows were present and the database still had
open descriptors. The latest row started at y=18,124. The enabled composer
and Send button started at y=18,290 in a 768-pixel viewport. The observer
exited unsuccessfully at the first-screen check and emitted no latency. The
fixture also lacks a message supplied by an embedded pattern unknown to
the room plan.

[FabriChat work package](https://github.com/commonfabric/labs/pull/10502).

## Topics

The workload seeded 100 topics through the real handler and checked every
receipt against the board index. An owner, a writer and a read-only member
opened the board in three independent browsers. All three used the delayed
Memory route and showed 50 distinct expected cards. An ungranted identity
was refused by the server. Two trusted Start gestures created public topics.
All three browsers agreed on each title's assigned number (#101 and #102)
and showed a count of 102. The browser click clocks were 3.3 ms apart.
All three screens showed both filings 5,241.9 ms after the first click.
This is one public batch.

The first concurrency oracle sorted the two filing numbers. That would
accept a swap of the two titles between viewers. The corrected oracle
compares each title and its number in the same order on all three screens.
Driver-side timings also include the browser control round trip.
The driver initiated both gestures without waiting for the first result. It did not timestamp two simultaneously in-flight requests on the transport.

The private backlink requires the same board with different visibility for
two authorized viewers. Refusing a nonmember of another space would test
a different policy. The current board and backlink query do not provide
the matched fixture, so this run used public synthetic rows. With that
contract unresolved, the 1,000- and 10,000-topic runs would only measure a
larger public board. The fork keeps those sizes available and reports the
100-topic run as a diagnostic. The board also lacks a production-parked
start and stable-media confirmation.

[Topics work package](https://github.com/commonfabric/labs/pull/10503).

## Follow-up decisions from review

- The storage verifier needs the acknowledged database and WAL. A reviewer
  repeated the check on a writable scratch copy with its volatile shared-memory
  file omitted. SQLite rebuilt the index. The verifier found the marker and
  the database and WAL hashes held. Both the wrong marker and a database-only
  copy failed. The procedure preserves the originals. This rehearsal tests
  recovery mechanics. M0.6 still needs independent device evidence.
- The cold-open budget leaves 200 ms after the 50 ms network round trip.
  The earlier illustrative split did not identify how much of that 200 ms
  could actually be spent on code transfer. The corrected Rust README
  keeps 250,000 compressed bytes as a provisional scaffold check. A ceiling
  for the engine still needs payload, bandwidth and overlap measurements
  plus owner agreement. M1.4 now stewards T-CORE-14 until a package
  introduces compiled functions and must exercise the test.
- An ordinary field with a nullable default had lost its default marker when
  the type checker examined the union. Creation now allows the default to
  supply that field and keeps a required plain null-only field mandatory.
  A proposed additional restriction on scoped writable types depended on
  an open LANG-17 question. The authoring package records that boundary
  for L.3.
- The graph control switched to the repository's canonical link builder.
  Repeating the run through a relative scratch path returned exactly 2,001
  snapshots at each of 100, 1,000 and 10,000 history revisions. Breaking
  the linked leaf payload or the link projection made its oracle fail.
- For Lunch Poll the shell navigation through the proxy is untimed. All
  three voters already have the poll open when gesture timing begins.
  The runbook now describes both routes. M0.1's acceptance text also
  names a production park explicitly.
- The workload survey now distinguishes attribution of a FabriChat reaction
  from the actor authorized to remove it. Its thread projection groups rows
  by their reference identity with a local map. It also records that the
  Lunch Poll option deletion path skips unkeyed legacy votes and that Home
  clears a provisioning refusal on either an eligible retry or replacement.

M0 remains open after all four browser workload investigations. Qualifying
storage, establishing production parking and matching the authorization and
display endpoints remain independent requirements. The implementation has
no official control-and-floor table or Gate A result.
