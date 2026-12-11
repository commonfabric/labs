---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Recorded the Build 50 Topics activity cutover and verified language costs."
---

# Serving an authored clock for Topics

The interactive Topics board adopted revision 30. Its handlers record the
filing time, effective last activity, visible comment count and comment revision
in a companion relation at the topic's key. Filing, editing, commenting,
retracting and linking can change the order. An unchanged title leaves it
alone. A captured future clock survives an earlier admitted event.

The stopped conversion copied every clock and ranked key on a private
copy. The old executable and paired database and journal reopened at the
previous event horizon. The live switch repeated conversion on a quiescent
snapshot and took 2.615 seconds from the stop through the gateway check.
It retained all 4,222 archived summary and detail records, their order,
75 receipts, 13 installed samples and one query binding. The only expected
search change was a single revision advance. The exact served source,
five cold reader screens, a public topic detail and the Service Manual
were checked on Tailscale. A vote on the copy confirmed once and kept focus.

Revision 29 remains the default artifact for a fresh startup catalog and
the capture importer. The earlier authoring surface can therefore open a
historical board. The live board instead opens its persisted successor.
Remaining Topics code includes snapshot import, archive-edit and URL checks,
parts of selected-item authority and old indexes. The stopped conversion is
also specific to the earlier physical layout.

## Looking up a matching row

Route Headline authors a first-match lookup with an ordinary find, optional
field access and a fallback. The prepared host selects the first authorized
match by canonical row key. Duplicate matches, no match, two actors and a
host reopen were exercised on public and issuer-scoped relations. At 100,
1,000 and 10,000 histories an exact lookup required 19 VM steps for a
public hit, 14 for a miss, and 21 and 16 for an issuer-scoped hit and miss.
The combined debug host's HTTP medians were 1.27, 3.70 and 1.42 ms.
Arbitrary authored sort order and general append order were still open.

An event array search can start at an authored numeric offset. A negative
offset counts from the end. A fresh HTTP install checked matching and missing
offsets, shape rejection and retained state. Both native and Wasm were
compared with plain source. Specializing fewer collection loops in the
verified plan decoder saved 2,382 compressed bytes on a matched isolated
build. After adding the other language forms the serving default Wasm was
247,463 compressed bytes, with a 102,009-byte search module and a
171,799-byte text module. Build 49 had exceeded the 250,000-byte Linux CI
ceiling by nine bytes. Build 50 kept the ceiling in place.

Source diagnostic review also found that a confidentiality floor alone
could be treated as the output's maximum permitted audience. The report
now asks the portable checker for a dynamic destination until a ceiling is
declared. A floor-only count and explicit public and audience-limited ceilings
exercised the distinction.

[Topics migration fixture](../../../runtime/core/server/tests/topics_clock_upgrade.py) ·
[View lookup fixture](../../../runtime/core/tests/composition/view_find.py) ·
[Original-module census](2026-12-11-compiled-row-original-corpus.md)
