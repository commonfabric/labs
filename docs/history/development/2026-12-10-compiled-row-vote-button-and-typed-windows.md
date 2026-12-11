---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the vote component binding, typed upgrade regression and measured first-window storage work."
---

# Voting with a registered button and reading a typed relation

The original Lunch Poll used cf-button for each vote color. Binding those
actions exposed a choice about the first click. Waiting for Lit would have
delayed an already usable form. The compiled screen mounted a native button
with the same verb, row and disabled state, then moved focus to the registered
component when it was ready. Chromium held the component request, cast a vote
using the native control and then used Space and Enter on the registered
control. The three gestures produced three cast requests. The standalone
button module occupied 68,488 bytes, or 21,325 bytes compressed with gzip.

Fresh installations could select SQLite columns from the compiler's stable
field IDs for public integer, string and boolean relations. A five-row window
over a 13-row sample took 64 warmed SQLite VM steps for typed columns and
43 steps for JSON. The typed path decoded the returned columns directly.
The workspace tests exposed a difference that an install-and-restore test
missed. A subsequent compatible field change needed to preserve the physical
layout across upgrade, not just the content of the old plan. The populated
upgrade fixture exercised typed defaults, retired values, unchanged receipts,
rollback and reopen. Prior JSON installations retained their storage.

The native storage binding measured SQLite page-cache activity around the
same indexed statement and decoder used by the board export. With 100,
1,000 and 10,000 generated topics, its first 50 rows caused four, five and
five cold page misses. Each run decoded exactly 50 rows and executed 360
VM steps with no sort or full scan. Warm repetition missed zero pages. These
are counters at the SQLite connection. Physical storage traffic and stable
media qualification still required separate measurement.

The operation replay added 100 native and Wasm cases covering dense arrays,
maps, sets, rows, records, boolean operations, JSON and string order. Another 22 search cases ran through the native ABI and an optional search
Wasm module. The browser requested that module when a reader searched Topics.
It could recognize a punctuation-only query while the host processed the
request. The host still decided which matching rows that reader could see.
The counted corpus reached 729 out of 787. Array callbacks, Unicode
normalization and regular expressions remained open.

A separate authored clock fixture exercised the trusted day outside Lunch
Poll. Missing or invalid host time returned an error and a genuine Unix epoch
stamp yielded day zero. A subscription to the fixture followed UTC rollover.
The existing poll continued to follow its configured civil timezone.

The external catalog test also caught the branch rehearsal embedding the
entire Checklist source in the server executable. The release moved that
fixture into a separately hashed file. The stopped checkpoint command used
the pinned source and a minimal display title. A branch could still be
verified and reopened away from the checkout.
