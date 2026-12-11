---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the shared demo cutover to Build 56 and its operator findings."
---

# Moving the shared demo to the authored FabriChat composer

The frozen Build 56 package was a78e55b6 on source tree 23cccbe8. The operator
stopped Build 55, saved the main database, its WAL and shared-memory sidecars,
and its restore journal, then checked their digests. The rehearsal included
rolling back to the previous package. The first new process became ready
five seconds after the stop and exited with its launch shell. A second launch
in its own process group reached sustained readiness 33 seconds after the stop.

Room Drafts needed to keep the owner-selected roster declaration already
present in its installed artifact. The source compiler alone did not supply
the install-time admission metadata. The first rehearsal correctly refused
the proposed display change. Supplying the original admission declaration
allowed the upgrade and preserved the room bindings. Both the FabriChat and
Room Drafts upgrades reported zero rewritten rows.

The stopped copy and serving database matched on 8,545 rows, 75 receipts, 61
sessions, 38 observer entries, two shared rooms, three admission rows, two
room-workload bindings and one adoption row. Route Labels was registered empty.
Local and tailnet reads returned all three changed or newly installed
descriptors. A copy of the serving database accepted a Lunch Poll cast,
suppressed its duplicate and settled the predicted ballot without moving the
focused card. The release bundle and first-document checks were updated to
find FabriChat's enabled main composer after the dedicated form argument became
an authored text binding.

[Feature decisions and measurements](2026-12-11-compiled-row-fabrichat-drafts-and-route-labels.md)
