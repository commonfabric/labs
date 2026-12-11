---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded Build 42 source capabilities, installation checks and remaining host dependencies."
---

# Referencing installed rows and sharing handler writes

## Resolving an order number

An independently installed Order Reader bound an integer order number from a
public Order Register to one durable row identity. The register allocated row
keys from request IDs. Changing the number kept the reader on the same order.
Deleting the order made the reference empty. Filing another order under the
original number left the old reference empty, including after restart. The
installer refused a provider that could recreate an arbitrary row identity.
An unbound reader and an ambiguous historical order number each had a distinct
operator diagnosis. The lookup used the typed SQLite equality index at 100 and
10,000 history rows. Ordinary write-time uniqueness still required work.

We chose an operator binding in the same space with an explicitly exported
public field. This exercised identity through deletion and replacement without
making a claim about protected references or cross-space grants. The two
patterns run in isolated installed-host tests. The shared demo's departure
pair continues to show live dependencies between two user-facing screens.

## Reusing a check and write

Two verbs in the independent Inventory Helpers fixture called a typed local
function that checked the stock row and wrote a movement. Arguments captured
the old value before the helper wrote. Subsequent reads saw the staged value.
The same source in an actor-scoped installation let a writer change their own
inventory while another writer's request refused. The installed fixture
reopened with both successful movements and no movement from the refusal.
Recursive, unbounded, and dynamically selected helper calls remained outside
the supported source subset.

Shipment Status used an ordinary switch to put, remove or refuse a shipment
scan. Adjacent empty labels selected one shared write, and the discriminant
was evaluated once. Initially the compiler could lower the branches but the
field lock could not identify two sites writing the same relation from one
verb. The compiler now derives each case write identity from its sorted typed
labels and enclosing switches. The existing update verb retained its
three-part identity. Reordering case arms and their grouped labels preserved
all locked identities. We left implicit fallthrough between nonempty cases and
arbitrary jumps open. The installed store reopened and accepted a removal
after a refused scan.

## Moving Topics presentation into the source

Topics declared its board cards and paging from the same public window used
by an independently installed Workshop. Workshop selected different title and
body fields. Both patterns' reader windows and search outputs admitted only
the declared fields. Topics also declared formatted text, bylines, edit and
comment controls, backlinks, and current and captured external links. A
Chromium test paged to the 51st captured link and back without losing the
comment on screen. Paging captured links bounded the number of rendered links.
The selected item's payload still contained the captured link array.

Related-topic choices and selected-detail presence still used Topics host code.
FabriChat still required its room presentation adapter. The number of apps
requiring a named browser adapter remained two of four. Snapshot import,
discussion enrichment, room admission and old-store paths also remained on
the server. Build 42's default Wasm measured 241,039 bytes gzip against the
provisional 250,000-byte guard.

The live upgrade preserved all 4,222 captured topics, 72 receipts, six installed
patterns and the existing departure binding. A vote against a private copy
confirmed once and preserved the focused card position.

[Installed reference proof](../../../runtime/core/tests/composition/natural_reference.py) ·
[Shared helper proof](../../../runtime/core/tests/composition/writing_helpers.py) ·
[Shipment switch proof](../../../runtime/core/tests/composition/handler_switch.py)
