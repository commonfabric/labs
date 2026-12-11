---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded Build 44 author-visible behavior, measurements and remaining host presentation."
---

# Tagged commands, row selection and statement removal

## Choosing an event variant

Catalogue Commands accepted two closed record variants with distinct string
tags. An exhaustive TypeScript switch selected a different write to stock in
each arm. The verifier required the matching tag guard before a variant-only
field could be read. Both arms could update the same relation using the stable
case identities introduced in Build 42. Missing tags, wrong tags, mixed fields
and late refusals left stock unchanged. A second viewer and a reopened host
observed the same successful writes.

Catalogue Notes compiled strict equality against null and undefined and
nullish coalescing. Omission kept existing stock fields, explicit null reset
them, and an empty string, false and zero were retained. The installer and
portable engine validated the same checked field shapes. Other kinds of unions,
open records, tuples and aggregate helper arguments remained open. The default
engine measured 248,901 bytes gzip against its provisional 250,000-byte guard.

## Holding or removing a row

An ordinary find by a declared natural key selected the first visible match
in the relation's normal opaque-key order. A historical duplicate did not
change that rule. The operator's separate unique-reference binding still
required exactly one match. The first lookup captured row identity. A staged
renumber kept that identity while a subsequent lookup selected the next match.
Staged deletion of the first duplicate also exposed the next match. Scoped
reads retained their caller-specific behavior. The portable implementations
agreed with JavaScript over the same ordered inputs.

Two installs on the release host used the same executable plan, typed storage
and 15 warm localhost requests per case. With 100 unrelated rows a matched
durable request took 5.66 ms median using ordinary reads and 6.15 ms with the
declared index. At 10,000 rows the medians were 9.96 and 5.23 ms. Capturing
one key took 23 SQLite VM steps in typed storage and 19 in JSON storage at
100, 1,000 and 10,000 unrelated rows.

Availability Notes used the language's collection remove method on a statement
found by identity in the same collection. An issuer retracted one of two equal
notes, a second writer was refused, and a successful retry preserved the
remaining note. The source checker rejected a structurally identical row from
a different collection. This used the single-occurrence statement layout.
Removing a shared placement without destroying its referenced entity, and
addressing one of multiple occurrences, required the general ordered
membership representation.

## Authoring more of a chat thread

FabriChat declared the room label, attachment directory affordance, selected
root text and key, thread draft key, edit badge and reaction counts. Projected
issuer rows contributed one vote per actor to each grouped reaction choice.
The template received a count and its viewer's selection. A separately
installed Field Specimens used different fields with the same bindings.
Chromium exercised reply, edit and reactions under different viewers,
selected different roots and checked membership revocation. The transcript
and selected-thread lists still required the named FabriChat browser adapter.

The checked switch preserved 4,222 captured topics, 72 receipts, seven
operator-installed patterns and the existing departure binding. A copied-store
vote reached authoritative confirmation once with stable card geometry.
One concurrent Rust test run transiently reported that another writer owned
its temporary database during reopen. The isolated rerun and full workspace
rerun passed. The store contention cause was unconfirmed.

[Tagged command proof](../../../runtime/core/tests/composition/tagged_events.py) ·
[Nullable input proof](../../../runtime/core/tests/composition/nullable_events.py) ·
[Find comparison](../../../runtime/core/tests/composition/natural_find.py) ·
[Statement removal proof](../../../runtime/core/tests/composition/collection_remove.py)
