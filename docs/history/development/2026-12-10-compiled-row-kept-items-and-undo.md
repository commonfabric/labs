---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record how a materialized item reaches its source row and how concurrent writes, retained history and connector delivery affect recovery."
---

# Editing a notice from either occurrence

An expanded notice yielded two distinct screen items. Their occurrence keys
were stable, but the test had to decode one to discover the row ID accepted by
edit and remove. We added the source ID to both projections. Either occurrence
could then identify the source row directly. A different issuer's request to
remove it was refused.

This changed the executable projection of already stored notices. Reinstalling
the new sample alone would leave the old stored emissions behind. The stopped
upgrade re-evaluated the verified callback for every source row, including
occurrences outside the current window. It required the same source, output,
audience, handlers and field identities, and refused a database with CFC
metadata. The host changed the stored projection, revision and plan together.
A failure during insertion kept the old plan and entries readable after restart.

The disposable fixture rebuilt 68 occurrences from 34 rows in 172 ms including
debug-host startup. The original receipt replayed exactly. Two issuers retained
their own entries and a third saw none. The indexed read took 48 SQLite VM
steps before and after another issuer added 128 rows. An online migration with
a shadow projection and catch-up remains open.

## Undoing one check in a commit batch

The public Checklist had kept only the batch's aggregate prior state. That was
insufficient to invert a specific caller's check when other events shared the
batch. The writer now records the actual Boolean before and after each retained
check, the typed row key and its ingress position. A later change to that row,
including a change away and back in the same batch, prevents undo. Old shared
batches without that evidence still lack an individual inverse.

In one two-writer run 64 updates completed in 81 ms, the largest batch held 14
events, and undo took 6.81 ms. Restart preserved both receipts. Labeled undo,
redo, reclamation and general inversion remain open.

## Reopening Topics after history expires

A parked Topics list could match its own unchanged revision after older event
batches had been trimmed. The host now reads its batch position and the durable
history floor in the same snapshot. A disposable fixture trimmed 60 batches.
The next subscription discarded the stale preparation and rebuilt once in
4.19 ms. Two viewers retained their distinct 60- and 50-card windows. An
unrelated commit above the retained floor still allowed a warm restore. The
fixture installed the floor directly. Other materialized views and a general
retention workflow remain open.

## Stopping a local Chatbot request

The original Chatbot offered Stop. The compiled sample had Clear, which ended
the caller's visible history but could leave work outstanding. The added Stop
action bound cancellation to the caller, dialog verb and active turn. A second
tab clearing the turn before Stop made the stale request unavailable. A
queued request canceled before dispatch survived a restart without reaching
the connector. For an already dispatched non-idempotent request, recovery
retained the unknown outcome. The active cancellation trial used one commit to
request cancellation and two for its terminal result. Production connectors,
prior-turn model context and verified FabriChat actions remained open.

## Importing the current Topics snapshot

The hosted Rust run passed the Wasm transfer check and reached the snapshot
importer, which refused the current Topics web-link plan. The importer had
pinned the preceding activity plans. The new plan retained the public source
layout and added locally owned link edits. We included its exact digest and
tested that a local writer could not retract a snapshot-owned link. A fresh
disposable import of the supplied snapshot contained 4,222 topics, 13,156
comments, 3,840 links and 2,075 mentions. The live board kept its own edits.
