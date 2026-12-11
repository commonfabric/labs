---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded Build 46 language, storage, and installed browser evidence."
---

# Writable child fields, structured button arguments and ordered appends

## Two components writing the same parent field

The parent of Writable Board supplied a reference to an existing Boolean
field on an issuer-owned row. One child toggled it using
`set(get() === false)`. The other reset the same field. The installed host
resolved the row from the mounted child and verified the declared field, site
and handler against the plan. The browser sent the site binding with the event.
Two browser sessions exercised the same component with separate private rows.

This implemented part of LANG-16 and LANG-36. The proof covered existing
scalar fields with static bindings. Supplier integrity and arbitrary labeled
target references still need LABEL-45 through LABEL-50. The implementation
refused this binding in a store carrying CFC metadata. An unknown argument in a
modified artifact initially caused HTTP 500. A verifier regression check now
requires an installation refusal for that input.

## Sending a typed command from a button

Tool Cabinet rendered Borrow and Return for each row. Both called the same
handler with a tagged record containing the selected row's key. Receive sent
a nested record holding two inventory entries as an array. Two browsers
observed a single committed revision for that delivery. An invalid later
entry left both counts intact. The installer checked record keys, required
members, tags and array shapes. The same checks rejected a projected slot
outside the permitted binding. This slice covered bounded literal structures
with scalar leaves and a selected row key. Dynamic discriminator expressions
and arbitrary object-valued view bindings remained open.

## Placing separate pushes in source order

Two ordinary pushes of identical records in a handler produced separate
identities and retained source order across retries and reopen. The compiler
used field-lock identities for allocation sites. A position independent of the
opaque row key preserved order. The host resolved the next position from an
index and applied the event's staged changes before the next push.

At 0, 100 and 10,000 preexisting rows, a JSON-backed relation took 53, 653
and 60,053 SQLite VM steps for one previous relation scan. Two indexed seeks
in the new path took 132, 164 and 164. The corresponding typed storage figures
were 71, 771 and 70,071 for the scan and 52, 66 and 66 for the seeks. The
empty JSON fixture paid for 79 extra steps. In one local run of 11 warm HTTP
requests per size, median time for a two-push request at 10,000 rows went
from 16.69 to 5.06 ms. These tests covered public unseeded collections. Mixed
layouts still have a scan fallback. The browser waits for the host to mint
identities before publishing the new occurrences.

## Reading a selected item's children

Topics revision 27 declared the visible Web-link window in pattern source.
Equipment Register independently declared a child window with a different
parent relation, projected fields and ordering. A visible parent, a checked
layout and an unlabeled store were prerequisites. An index recorded membership,
sort order and keys. The read projected each selected canonical row. Tests
covered retire, replay and recovery from a stale index watermark.

Adding 64 unrelated entries left index selection at 278 SQLite VM steps for
Topics and 38 for Equipment Register, excluding the canonical row reads. The
older Topics link writer and URL checks remained in service. Comment change
joins, activity clocks, inline mentions and backlinks also remained specialized.

## Serving the four workloads

The packaged default Wasm measured 249,667 compressed bytes against the
250,000-byte target. Search and text measured 105,848 and 175,235. The live
switch preserved 4,222 archived topics, 72 event receipts, the existing seven
installed patterns and the bound departure feed. Tool Cabinet, Writable Board
and Equipment Register were installed afterward through the operator socket.
Chromium opened each installed source and screen over Tailscale with a reader
session. Writable Board begins empty for a reader. Its mutation and reload
tests used two sessions against disposable data. A vote on a copy of the
shared database retained its focused card through authoritative confirmation.

[Writable child proof](../../../runtime/core/tests/composition/writable_child.py) ·
[Structured button proof](../../../runtime/core/tests/composition/tool_cabinet.py) ·
[Ordered push proof](../../../runtime/core/tests/composition/double_append.py) ·
[Selected child proof](../../../runtime/core/server/tests/public_item_window.py)
