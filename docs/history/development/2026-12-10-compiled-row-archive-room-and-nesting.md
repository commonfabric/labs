---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Recorded the Build 35 archive, room, file and child decisions and the separate Build 34 storage measurements."
---

# Preserving archived items, room links and nested card state

## One indexed archive and a compatible rollback pair

Topics declared the public archive fields returned by the checked item lookup.
The stopped migration moved both predecessor archive tables into one table
keyed by workload and row. It preserved summary and detail bytes and kept
the existing activity index's captured timestamps. SQLite read the selected
detail through its primary key. The host checked the item's public projection
and session before including archived detail. Archive and discussion
presentation retained the existing Topics behavior.

A populated rehearsal converted 4,222 items from a copy of the board.
The archive comparison covered 20,089,797 payload bytes. A failure injected
midway through conversion preserved the old format and rows. Retry completed
the conversion and the next invocation copied zero rows. The older host
refused a format 6 database. The rollback procedure pairs the pre-conversion
SQLite file with its matching restore journal and the earlier host. An
operator must account for writes accepted after taking that pair. [Migration and read fixture](../../../runtime/core/server/tests/item_archive_migration.py)

A canonical address can still point to an item that has disappeared.
The workspace returned “Unknown item” and cleared the prior record's title and
body. Chromium checked the missing address alongside reload, Back and
reauthorization after a lost connection. [Item navigation fixture](../../../runtime/row-client/test/item-route.cjs)

## Personal room admission and file ownership

The startup catalog bound the destination room to a checked source relation
in the authenticated actor's private partition. A rename changed the title in
an open subscription at the same room revision while keeping the room key,
messages and original address. Retiring the source row closed the subscription
and denied a subsequent read. The Cabinets fixture saved and reopened a personal
room in a separately installed Room Notebook, and refused a different owner,
a different destination, and a changed stored binding. Shared roster admission
still used the existing room-management service. [Directory fixture](../../../runtime/core/server/tests/room_directory.py)

Photo Notebook exercised the same checked row-file controls as FabriChat.
Only the row owner saw the upload action. An admitted peer saw the exact PNG
preview and could download the text attachment. Revoking membership cleared
the peer's view and blocked a new download. The owner retained both files after
reopen. This slice covered files on existing rows, alongside the earlier
atomic compose-and-attach path. Production profile invitations, standalone
file references and verified message authorship remained open. [File browser fixture](../../../runtime/row-client/test/row-files.cjs)

## A card's place and its saved state

The nested task-board fixture imported a card with two actions. The host checked
direct public parent and leaf projections, required a request-derived identity
for newly created parents, and required the host's request identity for every
new placement. The actor, site, leaf, parent and placement bound the token.
Two browsers observed the same public task and different viewer-owned marks.
Reorder preserved the rendered card and token. A move preserved the mark
while invalidating the old token, even when the task returned to its former
parent. Removing the parent detached its leaf. Moving the leaf to a valid
parent made the saved mark usable again, and deleting the leaf retired its
sparse state. An old receipt still replayed exactly after reopen. This
qualified one public nesting level with fresh installation. Independent
provider linkage for nested sites, protected inputs, general joins,
populated nesting upgrades and index bounds at scale remained open. [Nested occurrence fixture](../../../runtime/core/tests/composition/nested_occurrences.py)

## Evidence corrections and stream recovery

The Build 34 cloud comparison stopped because the plain JavaScript fixture
lacked the `publicItemRoute` declaration helper. The Build 35 candidate recorded
both item-route and archive declarations in the plain fixture and compared
them with the compiled artifact. The local comparison then reached Topics and
Lunch Poll and passed for all seven fixtures. That result was local evidence
for the candidate. [Plain/native comparator](../../../base/pattern-compiler/test/run-native.ts)

Four loopback trials killed the host after two delivered chunks. An idempotent
connector retried the same request with a fresh buffer. A dispatched
non-idempotent effect settled as unknown without another send. The cleared
Chatbot turn stayed out of its transcript while a newer queued turn finished
after reopen. The owner could still read the earlier terminal status through
its receipt. The test accepted 32,768 decoded UTF-8 bytes and refused the next
byte without persisting partial text. Arbitrary connectors, derived requests
and protected sink policy remained outside this evidence. [Stream recovery fixture](../../../runtime/core/server/tests/effect_stream_recovery.py)

## Reviewed actions and the remaining policy decisions

CFC §3.8 defines trusted UI. Module 09 specified the reviewed-action protocol
for the slice, including a canonical labeled disclosure snapshot, the
server's reconstruction of bound arguments, signed evidence and transactional
nonce consumption. The browser's native-activation check covered a narrower
dispatch rule on selected controls. Chat send and reply still entered through
ordinary admission. The open assurance question was whether a shell
session-key signature establishes the required evidence of a person's
gesture. Client-side label checks and guest-frame handling still required
separate rulings. Server-reviewed Chat admission and verified message authorship
remained unimplemented. [Trusted action protocol](../../specs/compiled-row-runtime/09-client-and-rendering.md#trusted-actions)

## Separate Build 34 managed-reader measurements

The storage rehearsal ran the exact Build 34 binary, SHA-256
`ad97e3c35d6e05830cb7f7faa52018cc6f13ca5af14f61c3267639a275d92c68` from
commit `224680535ded96072bab5cae0b3cde49c7a7eede`. It used two managed
read-only subscriptions to matched disposable typed and ordinary JSON
relations at 100, 1,000 and 10,000 rows. Both subscribers received the
same edit. After they disconnected the OS saw the SQLite descriptors close
and the writer lock release. The original and edit receipts and expected rows
matched after wake and reopen.

At 10,000 rows, Darwin live malloc totals fell from 40,221,728 to 11,466,432
bytes for ordinary JSON and from 40,216,912 to 11,466,768 bytes for typed
storage. RSS remained 87,600 and 84,624 KiB, respectively, after park. These
figures were process-wide snapshots. A separate primitive-chunk ownership
test measured 74,080, 564,608 and 5,520,320 payload bytes at the three sizes.
Two cloned reader roots shared the loaded chunks. A scalar edit retained
one extra 2,328-byte chunk until the last older root dropped.

An independent SQLite connection returned 50 indexed rows with 358 virtual
machine steps for ordinary JSON and 559 for typed at each scale. The
standalone cold pager observed 27, 28 and 30 misses for JSON and 28, 31
and 34 for typed. Those counts included schema reads and did not measure
physical device I/O or the host's full wake. The rehearsal left per-space
arena attribution and stable-media qualification open. These measurements
were taken on Build 34 separately from the Build 35 candidate checks.
