---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the Build 55 language, host admission and compiler measurements."
---

# Sharing room drafts, calculating routes and checking independent patterns

## Room drafts

The previous Tab Send fixture kept a separate draft in each browser tab.
FabriChat needs each authenticated person to resume their draft in the same
room. Room drafts captured the presence and fields of a nullable per-user
record in an immutable local. Its send handler compared both the submitted
text and revision with the current record before clearing it. An older send
could succeed while preserving a later draft containing even the same text.
The transaction and row scopes supplied these semantics without a new engine
instruction.

Chromium exercised two tabs with the same login. Other actors and other rooms
kept separate drafts. A revoked member lost its subscription and access to an
earlier receipt. After restart and readmission the member recovered that receipt.
FabriChat still needed a continuous text binding and a send contract shared
with its attachment path before it could adopt this fixture.

## Route planning

Route planning computed a rounded bay count, whole hours and fractional
utilization. The compiler retained JavaScript binary64 values across numeric
locals. Signed zero, infinity and NaN could occur inside the calculation.
The pattern rejected an indeterminate ratio and clamped positive infinity to
capacity. Durable Integer fields still required a finite safe integer. A
zero-capacity request was refused. Two Chromium sessions saw a keyboard
activation produce 2 hours, 3 bays and 0.75 utilization. The rows survived
restart.

The prepared Wasm event took 18.09 µs median. Reads of 1, 32 and 128 rows took
11.72, 177.80 and 703.79 µs on the development machine. The combined release
used 249,109 gzip bytes for its default Wasm module against a 250,000-byte
provisional ceiling. The two optional modules used 102,010 and 171,796 bytes.

## Declared Web-link inputs

Topics revision 33 supplied the verb name and the names of its URL, label and
kind arguments. The server checked the declaration against its event before
install and used the verified fields for admission. Document Index used the
same service with different names. The Topics executable digest stayed the
same. Snapshot ingestion, retained displays and the compatibility detail
address still used Topics code. A fresh import loaded 4,222 topics, 13,156
comments, 3,840 links and 2,075 mentions with zero unresolved entries. An
ordinary-JavaScript fixture initially lacked
the declaration. The differential harness now records the arguments from
executing the source and compares them to the compiled descriptor.

## Batch compiler checks

The corpus checker repeatedly checked the TypeScript standard library for
independent roots. Its batch path reused the compiler's library diagnostics and
resolved each authored source again. A regression case alternated roots,
added a global declaration and checked that removing it restored clean diagnostics. On the
same 12 original modules and four authored patterns, fresh checks took 15.63 s
and batch checks took 3.74 s. The per-module result digests matched. Each
measurement was a single local run. The complete unchanged census matched its
archived report byte for byte. None of the 477 unchanged originals compiled
and all 45 sources under row-patterns passed their locks. Route planning lived
in the separate compiler fixture suite.

[Room drafts](../../../row-patterns/samples/room-draft.tsx) ·
[Route planning](../../../base/pattern-compiler/test/fixtures/route-planning.tsx) ·
[Topics](../../../row-patterns/playable/topics.tsx)
