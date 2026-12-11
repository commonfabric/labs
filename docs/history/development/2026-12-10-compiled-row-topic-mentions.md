---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the local Topics prose-link design, scoped reads, and archive rehearsal."
---

# Numbered prose links on the local Topics board

The original Topics editor used a number as a completion query. Selecting a
result wrote an opaque reference key in the document and bound that key to an
explicit destination in the topic's reference map. The local trial used
`[label][#42]` for the public board's canonical topic number. The person's
label remained editable body text. An ordinary `#42` or an opaque key remained
text. The captured archive supplied its own public mention pairs. The host
retained the captured body and metadata, including opaque keys it could not
resolve from the body alone.

The trial indexed prose links from local filing and edit transactions. It
followed the current public topic number and emitted one backlink per source,
even when a body used the same destination twice. Removing the reference
removed the backlink. Explicit link facts were independent. The indexed reverse
statement stopped after a 51st hit, with up to 50 links in each direction
reported to the client. At 99 and 9,999 sources the same first 51 keys took
1,391 SQLite VM steps at each scale in the native binding test.

A keyed detail feed compared a digest of already authorized detail. It sent a
ready frame in place of repeating unchanged cold detail. A browser on a topic
outside the board window saw an added backlink and its removal without a detail
refetch. Revoking the viewing session removed the detail from the browser.
Source-number ordering and workspace-local links remained stable.

The local rehearsal imported the public 4,222-topic capture into a disposable
database, filed and edited a new source, reopened after a derived-index
rebuild, and checked that the captured rows and metadata bytes still matched.
The Topics executable digest stayed unchanged. Rich completion, protected
reference maps, and cross-space grants remained outside the trial.
