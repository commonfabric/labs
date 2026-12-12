---
status: historical
created: 2026-12-09
archived: 2026-12-09
reason: "Record of what a first prototype of a compiled relational runtime (pull request #10472) got wrong and what held up, written to inform the compiled row runtime specification."
---

# Lessons from the compiled relational runtime prototype

Pull request [commonfabric/labs#10472](https://github.com/commonfabric/labs/pull/10472)
built a first prototype of a runtime that compiles patterns to relational
plans: a package of about 112,000 added lines under
`runtime/compiled-runtime/`, with a TypeScript host, a Rust virtual machine
built as WebAssembly, six rewritten patterns, and benchmarks. It was reviewed
at commit `c42dbdfdc6` by two automated reviewers, by two further agents on
its author's behalf, and by a third review that ran its own probes.

This record states what those reviews found, as lessons, so that the next
implementation does not repeat them. The design that answers them is
[the compiled row runtime specification](../../../specs/compiled-row-runtime/README.md),
and the order of work is
[its implementation plan](../../../plans/compiled-row-runtime/README.md).

## How this record is organized

Three ledgers beside this file hold every finding, one entry each, with the
place in the source, the evidence, the rule that would have prevented it, and
the fix its source proposed:

- [Ledger A](ledger-a-own-documents.md), entries `A-001` to `A-463`: what the
  prototype's own plan, validation record, README, and description say. Its
  authors' lessons, its mechanisms, its measurements, its open problems, its
  targets, and the places where its documents disagree.
- [Ledger B](ledger-b-reviews.md), entries `B-001` to `B-174`: what the
  reviews posted on the pull request found.
- [Ledger C](ledger-c-further-review.md), entries `C-001` to `C-201`: what a
  further review found by running the code, with its measured floors and
  controls and its list of what to keep.

This file is the digest. Each lesson names the entries that show it and the
module of the specification that answers it. Each module's table of failure
modes then maps the entries to a numbered requirement and a test.

## Sources

Every comment and review on the pull request as of 2026-12-09 was read in
full and is in a ledger, and so is one comment posted on 2026-12-10:

| Source | Where | Ledger |
| --- | --- | --- |
| Codex connector review, 5 inline findings | [review 6267053475](https://github.com/commonfabric/labs/pull/10472#pullrequestreview-6267053475) | B |
| Cubic review 1, 60 inline findings | [review 6267167619](https://github.com/commonfabric/labs/pull/10472#pullrequestreview-6267167619) | B |
| Cubic review 2, 30 inline findings | [review 6271693143](https://github.com/commonfabric/labs/pull/10472#pullrequestreview-6271693143) | B |
| Cubic review 3, 2 inline findings | [review 6271746660](https://github.com/commonfabric/labs/pull/10472#pullrequestreview-6271746660) | B |
| Review by Codex for seefeldb: label expressiveness, causal identity, restart, benchmark endpoints | [review 6272360601](https://github.com/commonfabric/labs/pull/10472#pullrequestreview-6272360601) | B |
| Second review by Codex for seefeldb, with 3 inline findings: stale per-user view, capped window after wake, policy from an unresolved constant | [review 6272757808](https://github.com/commonfabric/labs/pull/10472#pullrequestreview-6272757808) | B |
| "Pattern composition and migration gaps" | [comment 7575409019](https://github.com/commonfabric/labs/pull/10472#issuecomment-7575409019) | B |
| "What direct compilation tells us about the pattern language" | [comment 7575485356](https://github.com/commonfabric/labs/pull/10472#issuecomment-7575485356) | B |
| Review by Claude for seefeldb, with its probes and evidence | [review 6272382330](https://github.com/commonfabric/labs/pull/10472#pullrequestreview-6272382330) | C |
| Follow-up: profile, hand-written control, proposed changes | [comment 7572264916](https://github.com/commonfabric/labs/pull/10472#issuecomment-7572264916) | C |
| Follow-up: guidance on the pattern surface | [comment 7572818682](https://github.com/commonfabric/labs/pull/10472#issuecomment-7572818682) | C |
| "Build static CFC checking for pattern authors", posted 2026-12-10 | [comment 7577239924](https://github.com/commonfabric/labs/pull/10472#issuecomment-7577239924) | B |
| Decisions for the next implementation | [comment 7575960547](https://github.com/commonfabric/labs/pull/10472#issuecomment-7575960547) | In the specification |

No other pull request referred to this one at that date.

## Process

**L-1. Build one path from a gesture to a screen before a second
subsystem.** The prototype built some of every subsystem at once. Most of
them had no caller in its runtime, and the scenarios its targets name were
never run. Federation, the client, the rule engine, and the bridge were
models exercised only by their own tests. Evidence: C-192, C-137, C-142,
C-143, C-166, C-175, C-187, C-045. Answered by decision D17 and by the plan's
milestones, each of which is one workload end to end.

**L-2. Correctness is established before any latency is reported.** No
benchmark checked its timed result against a recomputation, and no test
compared what a less-cleared viewer sees in two worlds that differ only in
hidden data. Evidence: B-130, C-186, C-073. Answered by
[Verification](../../../specs/compiled-row-runtime/14-verification.md) and
by the plan's rule that a figure is taken only after the four tests pass.

**L-3. A change to what CFC decides is classified against the specification
before it is written.** Most enforcement was new host code outside the
correspondence procedure. The code cited a section the specification
snapshot does not contain and kernel functions that do not exist. Evidence:
B-150, C-080, C-081, C-082. Answered by decision D9 and
[Labels and policy](../../../specs/compiled-row-runtime/08-labels-and-policy.md),
"The kernel".

**L-4. One script produces every figure, and documents quote its table.**
The same speedup appeared as four numbers. Compile time, function counts,
and the burst figure differed between the plan, the README, and the
description. Figures could not be reproduced at the head commit. Evidence:
B-117, B-118, C-191, A-446 to A-463. Answered by
[Targets and measurement](../../../specs/compiled-row-runtime/01-targets-and-measurement.md).

**L-5. Core machinery is reused and repository conventions are followed from
the first commit.** The package added its own hash, registered its tests
outside the repository's runner, and committed a binary with local paths.
Evidence: C-193, C-194, B-085, B-152 to B-156, C-195 to C-201. Answered by
the plan's standing rules.

## Measurement

**L-6. A read is reported three ways.** The headline read times were medians
of repeated identical reads, which a per-viewer result cache answered. The
first read of a 50-row window visited the whole history: 419 ms at 4,222
topics. A read after a relevant write took 307 to 385 ms, and a new viewer's
first read 552 to 659 ms. Evidence: B-115, B-092, B-166, C-168, C-124,
C-179, A-011, A-243.

**L-7. Delay is injected on a real socket, and a screen figure is taken in a
browser.** Every figure "at 50 ms" was a constant added to a time measured
inside one process. There was no client. Evidence: C-170, C-155, C-180,
C-183, A-208.

**L-8. Counts of work are taken by instrumentation outside the code under
test.** Round-trip counts were incremented by the code being measured, work
counters were bounded by the window size and did not count rows decoded, a
difference of sequence numbers was reported as a count of log writes, and
bytes written were an estimate. Evidence: C-171, C-172, C-118, B-123.

**L-9. A comparison ends at the same point on both sides, under the same
conditions.** The burst speedup compared 100 sequential handler calls with
no view and no viewer against a browser scenario. The cached-detail
comparison timed three reads against one. The wire-size ratio compared a
computed string length with captured traffic. Every figure for `main` was
quoted from another workload. Evidence: B-116, B-119, B-120, C-173, C-176,
C-177, C-181, C-182, C-184, C-185.

**L-10. A percentile needs enough samples.** With seven samples the reported
95th percentile was the maximum, with no warm-up. Evidence: C-169.

**L-11. "Durable" means the sync reached stable media.** The durable commits
ran without `fullfsync` on macOS: 0.09 ms a commit, against 3.93 ms with it
on. Evidence: C-108.

**L-12. Every target has a hand-written floor.** A control written by hand
for the first board read took 0.016 to 1.8 ms where the prototype took
hundreds. The same controls showed small ratios where the prototype claimed
large ones. Evidence: C-174, and the section "Measured floors and controls"
of ledger C.

**L-13. A missed target is reported as missed.** Several targets were
missed and presented against a looser figure. Test thresholds were 5 to 30
times looser than the targets, and one unit test asserted a 1 ms timing and
failed. Evidence: C-188, C-189, B-128, A-347 to A-352.

**L-14. Data is seeded by handlers, at the stated size, from a tracked
source.** The 4,222-topic dataset was an untracked file. One seed was
smaller than the scale reported, and the seeder swallowed handler failures.
Evidence: C-178, B-124, B-126, B-127, B-095, B-121, B-122.

**L-15. An assertion checks behavior and not a constant the code wrote.**
Evidence: C-190, C-157.

## Pattern language

**L-16. The source language is TypeScript as authors already write it.** The
prototype's language was a new set of declarations: relations with numeric
identifiers assigned by hand, views as operator chains, invented function
names where JavaScript has a method, and functions that throw when called,
so a pattern could not run as TypeScript. No existing pattern was
expressible. Evidence: C-001, C-002, C-007 to C-010, C-014 to C-016.
Answered by decision D3 and
[Pattern language](../../../specs/compiled-row-runtime/02-pattern-language.md).

**L-17. Handlers have arrays and records.** Lists were passed as strings
joined by newlines, composite keys were built by hand and diverged from the
canonical encoding, a bounded key scan was treated as complete, and a
multi-key order packed into one number overflowed. Evidence: C-005, C-006,
B-004, B-006, B-007, B-008.

**L-18. The system mints identity.** Row identity was a string the pattern
or the client supplied. A create handler given an existing identifier
overwrote that row, one sender's offer overwrote another's, and a statement
identifier that omitted its issuer collided across issuers. Evidence: C-011,
B-015 to B-018. Answered by decision D5 and
[Data model](../../../specs/compiled-row-runtime/05-data-model.md).

**L-19. The acting principal, the time, and clearance come from the event's
context.** Handlers took the author, the time, a sequence number, the
profile a message is attributed to, and the caller's clearance as arguments.
The demo client named the caller in the request body. Evidence: B-012,
B-013, B-014, B-093, C-079, C-167.

**L-20. A rewritten pattern keeps every authorization decision of its
original.** More than sixty review findings on the six rewritten patterns
were missing checks: a handler that deletes any row, a membership handler
with no owner check, a capability copied to a caller with no access, a
directory that lists direct rooms to non-members, and a poll that lets a
non-member vote and joins them. Authorization was a fixed menu of host
checks, each added for one demo. Evidence: C-012, C-018, B-019 to B-023,
B-131.

**L-21. A row can own state, and a pattern takes inputs.** A sub-pattern per
row with its own state could not be expressed. A pattern took no arguments,
could not receive a bound query, and had no place for a message type
installed after it shipped. Evidence: C-003, C-004, C-017, B-010, B-011.
Answered by decisions D7 and D8.

**L-22. Every value has one static type and one representation.** Three
numeric representations shared the type `number`, and mixed arithmetic
replaced an operand with zero. A value of unknown type was compiled as a
string. An absent row, an empty field, and an omitted field were not kept
apart. The call graph was not closed, and effects were not inferred through
helpers. Evidence: B-001, B-002, B-003, B-005, B-030, B-113. Answered by
decision D4.

**L-23. What an author maintains by hand goes stale.** A hand-maintained
index was not updated when its source changed, a vote was accepted for an
option that did not exist, removing an option left its votes, and a
per-user preference was written into a shared relation. Evidence: B-023 to
B-027, C-013.

## Compiler and plan

**L-24. A construct outside the language is a compile error.** Twelve sites
in the lowering replaced unsupported code with `null`, an empty string, a
slot chosen by a hash, the left operand, a call on the first declared
relation, or a constant, with no diagnostic. Over a corpus of 289 pattern
files that was 6,904 silent drops, no dispatchable handler, and no view. A
counter compiled to an increment with no write. Evidence: C-019 to C-033,
C-037, B-032, B-111.

**L-25. No behavior depends on a name.** A pattern-local type name selected
privileged compiler behavior. Helper names, relation names, and the first
integer column selected others. The runtime hard-coded conventions of the
demos, and the supported feature set equaled what the six patterns used.
Evidence: B-031, B-033, C-039, C-140.

**L-26. Policy that does not resolve is an error.** An integrity floor and a
trusted-surface declaration given through a named constant the compiler
could not resolve were dropped with no diagnostic. A clearance check ignored
plain relations, and static taint was computed and never read. Evidence:
B-029, C-042, C-043.

**L-27. The census is the compiler.** "95.79% of callbacks lower" came from
a syntactic deny-list that never called the compiler. It classified
callbacks that delete rows as pure, counted an empty scan as fully lowered,
and did not count nested bodies. Evidence: C-034 to C-036, C-038, B-034 to
B-039, B-136.

**L-28. Plan identity covers what executes.** The plan hash covered the file
name and the diagnostics, was canonical only for one compiler, and was never
recomputed at load. The bundle had no format version. Evidence: C-040,
C-041. Answered by
[Compiler and plan](../../../specs/compiled-row-runtime/03-compiler-and-plan.md).

**L-29. The compiler's choices of plan are checked against recomputation.**
The lowering ran a map over every row before a window and a filter after a
left join. Evidence: C-044.

**L-69. A forbidden flow is reported where it is written.** The prototype
checked flows when an event ran. A handler that wrote a public constant
only when a private row existed would be refused at run time, with nothing
that named the lookup that controlled the write. A review comment
recommended a static check as the next compiler milestone: track what
influences a write's value, its destination, and whether it happens,
through helper calls, report a flow the declarations forbid as a compile
error at the write, keep the check at run time where the decision depends
on a row, a grant, or the caller, and explain a refusal from the same
source locations. It named three cases as the first acceptance test, and
queries as the second step. Evidence: B-171 to B-174. Answered by
[Compiler and plan](../../../specs/compiled-row-runtime/03-compiler-and-plan.md),
"Static flow checking", and by
[Labels and policy](../../../specs/compiled-row-runtime/08-labels-and-policy.md),
LABEL-88.

## Core execution

**L-30. A branch on a hidden value labels everything after it.** A handler
that returned early under a secret comparison returned a public value. A
register not assigned in the untaken arm kept its old label. A write after
the branch's label was popped put the secret bit in public storage. Loops,
`break`, and `continue` had the same gap, and so did a conditional
expression. The virtual machine and the verifier accepted all of them.
Evidence: C-064 to C-068, B-028, B-041. Answered by decision D12.

**L-31. Everything a caller can tell apart carries a label.** Fault codes,
fuel used, timings, work counters, the result of an existence test on a
missing key, the number of hidden rows in an audit record, and a public
counter of confidential comments all reached callers who could not read what
they depended on. Evidence: C-066, C-069, C-070, C-071, C-086, C-089, C-098,
C-101, B-074.

**L-32. Meaning is defined by an implementation written independently.** The
reference interpreter was a structural port of the virtual machine and was
also production code on two paths, so the differential test could not find a
flaw both shared. The corpus was fifteen hand-written tests that compared
written tuples by encoded bytes. Evidence: C-054 to C-057, C-059, C-073.

**L-33. The verifier checks a whole plan, including labels, or the host does
not trust it.** The verifier checked one function. It left slots, relations,
sinks, label operands, sizes, and manifests unchecked and checked no labels,
while the host declared that it trusted the verifier for flow precision.
There was no static judgment per observation and no trusted boundary for a
proof. Evidence: B-048, B-049, B-053, B-054, C-047, C-048, C-063, C-072,
C-074, C-075.

**L-34. A missing lattice entry is a fault.** A missing pair fell back to
the numeric order of interned identifiers, and the lattice and the caller's
cleared classes were inputs from the host. Evidence: B-040, C-060, C-061.

**L-35. The host enters the engine once per message, and selection fields
are columns.** View kernels entered the virtual machine once or twice per
row, the fields a view filters and orders on were inside an encoded tuple,
and the host sent the encoded function on every call. The first board read
at 4,222 topics spent 125 ms in 8,447 calls and 37 ms decoding rows.
Evidence: C-046, C-113, B-094. Answered by
[Core execution](../../../specs/compiled-row-runtime/04-core-execution.md)
and [Store and commit](../../../specs/compiled-row-runtime/06-store-and-commit.md).

**L-36. Compiling functions directly is admitted by measurement.** Direct
compilation to WebAssembly was no faster than the interpreter on first
surface, on a window after an edit, or on a durable vote, and grew the
module from 126 to 328 KiB. One run crossed the boundary in 4,574 frames
carrying 16.1 MB. Evidence: B-050, B-051. What it showed is that the cost
was in the boundary and the plan, and that the language needs static types
before a function can be compiled at all.

**L-37. Fuel bounds time and memory, and one function cannot disable the
engine.** Fuel was charged for keys returned and not entries examined, the
verifier allocated without a bound, an on-demand read restarted a function
with full fuel up to 128 times, a regular expression was recompiled on each
execution, and one trap could disable the engine shared by every space.
Evidence: C-050 to C-053, B-042, B-043.

**L-38. String and regular-expression operations have one stated meaning.**
An anchor matched at every scan offset, a Unicode property was accepted and
evaluated as a different one, lowercasing was partial, the host stripped a
leading byte-order mark and so changed primary keys, and the two executors
differed on one string operation and on resource exhaustion. Evidence:
B-044 to B-047, C-058, C-059, C-062.

## Labels and policy

**L-39. The meaning of a label is stored with the data.** Label identifiers
in stored rows were indexes into a table that lived in the process. After
SQLite was closed and reopened, the engine minted placeholders, and a reader
authorized for a label joined from two classes was refused the row they had
just read. All policy state was process memory. Evidence: B-071, C-085,
C-103.

**L-40. A memoized decision is keyed on the policy and grant positions.**
Viewer and grant epochs were the constant 1, so a revoked grant stayed in
the memo. A viewer-relative check was cached without the viewer, and cached
decisions survived a policy change. Evidence: C-084, C-132, B-065, B-073.

**L-41. Authored policy keeps the specification's structure.** A clause
could not express alternatives or an expiry, so "either of two readers"
required both. Authorship, the represented principal, and the authorized
writer were one flag. An integrity floor was a bare string. The classifier
marked hereditary atoms as bound to a value, and treated an ingest atom as
provenance. Joins concatenated clause lists. Evidence: B-055 to B-059,
B-066 to B-070, C-083. The interner underneath could already represent
alternatives and expiry (B-162).

**L-42. Evidence at a boundary is complete and bound to what it approves.**
The boundary check could not receive a purpose or a consumed intent. A
discharge matched its reference and ignored its digest, so an approval of
one value satisfied a rule for another. The commit check lacked the entity
and position. A single-use grant was consumed before the decision
succeeded, and grant checks ignored grantee, resource, and expiry.
Evidence: B-060 to B-064, B-072, C-100.

**L-43. Value labels are kept apart from membership and order labels.** A
row's label was the join of every field's, so a list of titles was refused
to a reader who could not read a staff-only note on the same rows. Evidence:
B-052.

**L-44. A row-set read fails closed, and a request cannot loosen it.** A
request-level override changed an operator declared to fail. Only two
operators carried a mode. The skip audit log was an array in memory, and its
record told the viewer how many rows were hidden. Evidence: C-086 to C-092.

**L-45. Authority is checked when a reference is followed.** Authority was
not rechecked at dereference. A bare target identifier was enough to query
backlinks, a member set that was empty accepted every issuer, and statement
commits skipped write authorization. Evidence: B-075, C-077, C-078, C-093
to C-097.

**L-46. Nothing verifies evidence it built itself.** The server built the
trusted-gesture attestation with passing defaults and then verified it. The
standalone verifier accepted an unsigned attestation. Signatures and
certificates were symmetric MACs or unchecked strings, a lease MAC was
reproducible from public fields, and action tokens were an unkeyed hash.
Evidence: B-110, B-080, C-102, C-147, C-148, C-159, C-164, C-165.

**L-47. Timing is designed, not left out.** Nothing shaped, coarsened, or
batched delivery, and handlers read a millisecond clock. Evidence: C-105,
C-138, B-009. Answered by decision D13.

**L-48. Lifecycle operations do not widen policy.** Branch merge, undo,
recovery, and schema evolution could widen or revert policy. Evidence:
C-099.

## Store and commit

**L-49. Two actions never share an identity, across a restart included.**
The default event identifier was a counter in memory. After a restart, a
second new topic got the first one's entity identifier and replaced it.
Three different hash constructions minted under one prefix, and a snapshot
import reset the counters. Evidence: B-076, B-077, B-078, B-138.

**L-50. One batch, one transaction, one sync.** Each event was its own
transaction and sync, and group commit existed only for seeding. The shared
and per-user writes of one event committed in separate transactions.
Evidence: C-106, C-107.

**L-51. A write costs its own rows plus one log record.** One row write
touched five tables and stored the row's bytes several times. History,
postings, and the log grew without bound, the log could not replay its
wave, and there was no checkpoint of the write-ahead log. Evidence: C-109
to C-112, C-114.

**L-52. One store.** There were three store implementations, and the tests,
the runtime, and the benchmarks each used a different one. The custom store
held the database in memory and had untested crash windows. A partial final
frame made a store unopenable. Evidence: C-115, C-116, C-117, B-079, B-081
to B-088. Answered by decision D10.

## Views

**L-53. A view is maintained while it has a consumer, and subscribers get
changes.** The host acquired and released a lease on every view at mount,
so no view was maintained. Output was rebuilt per viewer on each read that
missed the cache, subscribers received full results, the cache was cleared
on every commit to a bound relation, and each new viewer paid a full scan.
Evidence: C-119 to C-123, C-125, C-126.

**L-54. Bounded state is exact or is not used.** A window checkpoint capped
at `max(4K, 256)` candidates gave the wrong winner after a wake: with 257
rows of which 256 were then lowered, the woken view returned −1 where a
fresh one returned 0. A capped window returned nothing after a wake followed
by deleting the top rows. A retraction of a spilled aggregate row was
dropped, giving a count of 70 over 69 rows. Evidence: B-090, C-129, C-130,
C-131, A-009. Answered by windows that seek a full index, in
[Queries, views, and rules](../../../specs/compiled-row-runtime/07-queries-views-and-rules.md).

**L-55. A view's inputs include what it reads indirectly.** A per-user
catalog stayed stale after a membership write it read through a function,
even after a refresh. A relation read inside a kernel forced a full rebuild
on any change, and parked catch-up was proportional to all changes and not
to relevant ones. Evidence: B-091, C-127, C-128.

**L-56. An accepted composition equals recomputation.** An aggregate feeding
a window was accepted by the compiler and returned an empty result.
Evidence: B-089.

**L-57. The recomputation test runs generated sequences on the production
store.** The oracle was one scripted scenario on the in-memory store, and
it missed both defects of L-54. Evidence: C-133.

**L-58. Scaling failures are found by measuring at size.** The prototype's
authors found four only at 10,000 rows: a window checkpoint that serialized
every row added about 77 ms to a cold wake; parking closed the file and left
13.17 MiB in the heap; interning viewers' ceilings as classes produced 2^V
classes for V viewers; and scans inside view kernels made a 10,000-row pull
perform 10^8 serializations. Evidence: A-009, A-018, A-019, A-020, and
A-254 for a cold open that doubled with size at equal row counts.

## Across spaces and servers

**L-59. A refusal crosses a boundary as a refusal.** A refused foreign read
reached its consumer as success with zero rows. A missing companion read as
an empty relation. A field with no name was taken by position. A left join
could not tell an absent match from a present empty one. Evidence: B-096 to
B-099, C-136.

**L-60. Parameters and requested fields are sent to the source.** A
companion returned 100 rows, and 10,000 at a larger size, for two matches,
and cross-space relations were fetched whole on every query. Evidence:
B-101, C-134, C-153, C-158.

**L-61. Labels are translated at a boundary, field by field.** The foreign
adapter rebuilt field labels from the row label, a foreign identifier was
looked up in the local table, identifiers were compared across interners, a
public result skipped the integrity check, and redaction left labels inside
capability values. Evidence: B-100, B-102 to B-105, C-154.

**L-62. Federation is tested between processes, with a revocation in
flight.** The four servers were objects in one process, parallel calls ran
serially, nothing authenticated the consumer, lease issuance ignored the
grant's grantee and took the ceiling from the requester, and a fenced commit
still committed when the grant was revoked after the check. Evidence: C-144
to C-152, B-106 to B-109.

## Client

**L-63. The first slice has a real client.** Cold load, prediction, and the
slot bridge were function calls in the server's process, client state was
literals written by the code under test, and predictions were hand-written
operations that were not handler code and were not connected to the
runtime. Evidence: C-155 to C-158, C-163, C-166.

**L-64. A value redacted in one representation is not sent in another.**
Evidence: C-160, C-161, C-162.

**L-65. A rewrite is checked against the original's behavior.** Adding a
room member wrote the membership and sent no invitation. Views were not
scoped to their room or topic, a directory kept the 50 oldest rooms, a
picture could not be cleared, and a mention pattern lost its word boundary.
Evidence: B-112, B-144 to B-149.

## Effects

**L-66. The outbox checks the sink's ceiling and delivers once.** The outbox
had no ceiling check and resent after a restart. Reactive writes and
external effects had no migration target. Evidence: C-104, B-114. Answered
by [Effects and agents](../../../specs/compiled-row-runtime/10-effects-and-agents.md).

## Migration

**L-67. An importer gives what the handlers would give.** The snapshot
importer and the live handler produced different backlinks. The bridge
imported a value that looked like a capability as one, defaulted its ratchet
baseline to public, aborted on a `bigint`, and used a fingerprint that was
not injective. Evidence: B-137 to B-143, C-141.

**L-68. Existing behavior needs a stated path or a stated end.** Shared
writable inputs and aliases, collections with attachments and nested values,
session, user, and space scope, existing pieces, and schema evolution had no
equivalent. Evidence: B-132 to B-135. Answered by
[Lifecycle and migration](../../../specs/compiled-row-runtime/13-lifecycle-and-migration.md).

## What held up

These parts of the prototype worked and the specification keeps them, in the
same or another form.

- Application logic can live in authored TSX. A change to a ranking
  expression in the pattern source alone changed the winner from one option
  to another (B-157).
- The relational model: rows, statements with issuers, views as queries, and
  handlers that write rows (B-158, B-163 to B-165).
- Durable membership survived a restart, and delivery across sessions worked
  in two real browsers (B-159, B-160). The package type-checked and its own
  suites passed (B-161).
- The label interner represents alternatives and expiry, and cleared and
  mixed-author cases behaved correctly (B-162, B-167).
- Real pattern functions compiled directly and replayed byte for byte across
  two native builds (B-168), and static label facts can discharge run-time
  branch checks (B-169). An existing proposal for pattern factories is a
  starting point for converting closures (B-170).
- The four-arm attribution: storage is not the bottleneck, and binary tuples
  with a fast label check are not enough without maintained views (A-027,
  A-234 to A-237).
- The fixes its authors made after measuring at size: ceilings checked at
  the boundary and not interned, memory released on park, and lazy lookups
  inside views (A-018 to A-020).
- The items under "What to keep" in ledger C.

Two points of disagreement are recorded in ledger C and are settled by the
specification. The first review advised against building on the package as a
whole, and its follow-up said the package was worth carrying forward because
no defect came from its architecture: the specification starts a new
implementation and keeps the design elements above. One review listed
pushing and popping a branch label with structured control flow as worth
keeping, and the follow-up's fix was never to pop: the specification never
pops, and admits a narrowing only with a proof (decision D12).
