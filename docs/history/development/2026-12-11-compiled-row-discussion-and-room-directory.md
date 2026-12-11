---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded Build 47 selected discussion and room-directory decisions."
---

# Reading edited discussion pages and opening admitted rooms

## Rendering an edited discussion from its declaration

Topics revision 28 declared the entries, parent key, order, writer and
edit relation for its selected discussion. Each edit named an entry in the
same parent and carried that entry's issuer. The host checked these conditions
in the writer transaction. A refused cross-parent or cross-owner edit left
the previous contents and visible count intact. A reader could fetch the
current page after an edit or retraction. A stale index watermark triggered
a rebuild from canonical rows.

Maintenance Journal used the same declaration for machine service entries.
Its Chromium test opened a second page, retracted the remaining entry there
and observed the new page. An independent 4,222-topic archive check compared
the stored archive hashes before and after an actual write and reopen.

For 100, 1,000 and 10,000 source rows, a maintained-count query took 13 SQLite
VM steps and the first 50 index entries took 547. These exclude the subsequent
canonical row reads. On the final run, a two-row HTTP page including decoding
took 1.92, 2.04 and 2.15 ms median over 20 samples. An earlier run measured
11.08 ms at 10,000 rows. The index work was stable across runs. The two HTTP
runs were insufficient to establish a latency bound.

The current reader still uses Topics services for prose mentions, backlinks
and activity clocks. Existing raw callers retain the old detail response
and the previous discussion indexes still receive writes. The new declared
window refused reads and writes in a store carrying CFC metadata.

## Admitting a workload to the shared-room directory

Room Notebook and FabriChat used the same browser directory. The authenticated
first response supplied the directory capability after a successful admitted
read. Room creation, binding, member removal and subsequent navigation used
the active workload. A room owner explicitly bound Room Notebook to a room.
A browser then opened the notebook there and recorded a value. On revocation
the member's notebook closed and the room link disappeared. Navigation to an
unbound workload discarded a delayed directory response. A synthetic event
could not trigger member removal.

The unscoped API and the older stored FabriChat authority are still in use.
The source-declared discussion and room-directory changes made no new decision
about trusted guests or acceptance of labeled shared-workload data.

## Correcting the first-screen check

GitHub runs on Builds 43 and 44 expected Topics to download its named
presentation module. The current compiled screens render without it. The
browser probe now checks that none of the four current screens downloads that
module. It still requires an authoritative first layout, the expected heading
and the same first-frame API traffic.

The copied store and live switch retained 4,222 archived topics, 72 event
receipts, ten installed samples and the departure feed binding. The operator
then installed Maintenance Journal and Room Notebook. An existing Tailscale
reader opened the notebook directory and the journal's Shop press detail
without writing to the shared store. A copied-database vote confirmed once
and retained the focused card through confirmation.

[Edited child proof](../../../runtime/core/server/tests/public_edited_window.py) ·
[Admitted room proof](../../../runtime/core/server/tests/named_room_admission.py) ·
[First layout probe](../../../runtime/row-client/test/first-screen-probe.cjs)
