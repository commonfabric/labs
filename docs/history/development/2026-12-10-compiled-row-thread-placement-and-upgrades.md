---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the thread placement contract and local evidence for kept rows, online upgrades and SQLite pressure."
---

# Showing one FabriChat reply in two places

The original room had two different facts behind “Also send to the
conversation.” The checkbox belonged to the person composing in that room.
The placement of the message belonged to the reply and was visible to the
room. Copying the sender's preference to every viewer would have changed the
other viewers' composers. Rendering a second message would have split edits,
reactions and attachments between two identities.

The compiled pattern stored the preference under the current actor. Its new
reply verbs took an explicit placement argument. One transaction wrote the
message and, when selected, a marker with the same key. The room projected
markers for its returned messages. A click on the main copy opened the
original root. Chromium exercised the real CFCheckbox through Space, checked
the separate member's preference, compared both rendered message keys, then
reloaded. The original component's cell, form buffering and keyboard tests
also passed. The new source retained the old verbs for existing callers.
The stopped upgrade test reopened populated public and personal rooms, retried
old receipts and compared the logical rows before and after the upgrade.
Quote composition, retitling a thread and profile-backed identity remained
open. Adding a private setting also made the whole General projection
ineligible for the existing all-public preparation cache.

## Measuring the other work packages

An installed notification pattern adapted the original manager's row-local
flatMap. JavaScript, native Rust, the optional Wasm build and the SQLite view
agreed on fourteen observations, including repeated labels whose stable
subkeys kept them distinct. The issuer window used 48 SQLite VM steps before
and after 128 unrelated source rows. A public window used 29 steps in a
separate mixed-audience fixture. The eager Wasm measured 249,740 compressed
bytes against the fork's 250,000-byte ceiling. Including this evaluator in
that build exceeded the ceiling. Keeping it in a separate 253,856-byte
differential build let the normal browser read the stored view without an
extra download. General joins and migration of a populated kept view
remained open.

A bounded online field addition and a 100,000-row transforming migration
exercised different lifecycle requirements. The first could refuse oversized
rewrites before changing any rows. The second copied a public Integer field
in bounded turns, tracked concurrent changes and swapped the layout in one
transaction. In one local run, 3,254 same-space writes committed and their
p95 moved from 5.92 ms to 9.28 ms. The cutover took 22.41 ms. Earlier trials
recorded ratios of 1.76 and 2.84, so the last ratio alone could not qualify a
general latency bound. Protected and indexed transformations, the deployed
hardware and the history retention policy remained open.

Under uninterrupted writes, passive SQLite checkpoints competed with managed
readers. An 8 MiB pressure threshold let the affected space drain its own
readers before taking a shared writer slot. An older unmanaged snapshot
produced a retryable refusal, and repeating the same event after it closed
produced one receipt. In a paired 10,000-commit test on the combined branch,
allocated WAL peaked at 359,152,792 bytes without the handoff and 8,433,672
bytes with it. The combined run admitted the quiet space while a hot writer
waited. One accepted transaction could cross the threshold. These figures
covered local managed readers and a bounded event workload.
