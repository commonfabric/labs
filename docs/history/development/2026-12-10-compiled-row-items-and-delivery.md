---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Recorded the Build 34 item navigation, form, directory and delivery decisions."
---

# Opening items and delivering independent submissions

## Opening a record

Topics and Workshop Ledger used the same selected-record controller. The
installed descriptor declared a checked public lookup and a key format. Workshop
Ledger opened an opaque key containing a slash and a space. Topics used its
existing numeric URLs. Both supported reload and Back. Fetches and streamed
updates carried the session identity. The browser cleared the old item on
disconnect or an identity change. An archive rehearsal opened discussion on a
copy of the 4,222-topic board. Topics still supplied its discussion model,
search controls, activity and archive enrichment.

Opening an item by ID required a definition of its address, lookup, and lifetime
when its viewer changed. A bare record key did not specify those. Keeping the
existing numeric links required an explicit key format. Adopting that metadata
on reopen required the same plan digest, public lookup and field lock apart
from its revision. The item controller went into the existing app module to
avoid a separate script request. Review found two additional cases. A navigation
that changed the room while retaining the item key had to repeat admission. A
scoped subscription that reconnected while the browser was still online had
to refetch the selected item. Chromium exercised a refused destination and a
closed event stream on the same document URL.

Build 33 CI exposed a fresh-import regression missed by the populated-board
rehearsal. The importer had assumed every empty destination held the old search
version table. The corrected stopped importer invalidated the current empty
binding so native startup could rebuild the index. The original transition
test covered sparse numbering, tombstones, historical ownership and links.

## Attaching files

Two Notebook forms submitted the same checked verb. Selecting a different
file on each and submitting the second first exposed why a workload-wide
search for the first matching form was the wrong binding. File selection
became state of each mounted form. Both the source-authored template and
the generated screen dispatched the public action declared by the descriptor.
The existing server-side composer still admitted and committed the row and bytes.

A Chromium test dropped the HTTP response after the generated form's bundle
committed. Retry submitted the exact binary packet, returned the original
receipt and left one row and file. The test read each file from its own row and
checked its bytes. A reader had no visible picker. The room and thread composer
also passed the existing shared FabriChat test. This work removed the branch
over send and reply verb names. FabriChat's thread editor, per-message upload
and file directory still needed their own replacements.

## Admitting a room directory

Home and Cabinet Directory used checked actor-private selections and favorites
over a separately bound destination. Renamed fields and verbs in Cabinet
Directory exercised membership, revocation, and restoration. A directory
entry required both roster admission and an owner binding for the destination
workload. Restoring a favorite never conferred membership. Previously published
Home editions had different selection and favorite capabilities, so the
upgrade retained the existing edition boundaries. Review also found that a changed executable could inherit an old Home
permission during a compatible upgrade. A regression reproduced the leak of
one roster entry. The correction bound that permission to the exact historical
Home executable, field-lock edition, identity and verified directory
declaration. A changed executable still used the ordinary directory under the
existing local policy. Personal-room provisioning and lookup remained separate
work.

## Receiving changes

A single FIFO let one refused peer block an unrelated destination. In the old
three-host restore rehearsal, regranting the second destination did not release
its two pending events. A worker per local destination or authenticated peer
and target preserved order for operation aliases at that destination. The
second destination committed both events in order while the first remained
blocked. Regranting the first released both of its events without adding
receipts at the second. A local test also removed a grant while its writer was
blocked. This exercised recovery and independent progress. Sustained queue
fairness and protected remote delivery remained open.

Two public Lunch Poll histories started with the same ten writers, reader
and civil day. One added 80 retries, a conflicting payload and a refused reader
write. Each seed compared 492 subscription deltas, the three viewers' snapshots,
actor-scoped receipts and reopened ballot rows. Both histories committed the same
92 turns. An independent tally calculation caught a deliberately omitted cast.
The public protocol exposed no fuel counter. Internal fuel equivalence, timing
and evidence-qualified replay remained separate requirements.

Trusted FabriChat presentation and production cutover remained outside gates.
