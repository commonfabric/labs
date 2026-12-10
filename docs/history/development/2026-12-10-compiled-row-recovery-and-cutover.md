---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the two local cutover decisions and the gaps found in recovering a connector request."
---

# Local cutover decisions and effect recovery

We rehearsed both owner decisions on independent, disposable spaces.
The source fixture committed through the original memory engine and closed
before the copy. A single-space row host opened the ordinary session, view and
event APIs on a private Unix socket. A TCP connection to its logical origin
failed while staging. The transition session and its independent observer
compared one explicitly public source row with the new view. A local rejection
discarded the staged store and the original engine accepted another commit.
Acceptance reopened the staged store on TCP and a fresh browser-protocol actor
read the carried row under its newly minted identity. Both source files
retained their original digest throughout comparison and promotion.

We used a transport boundary because LIFE-27 excludes transition-only rules
from the row engine. The private socket also works for serving an ordinary
local application. This exercise began with a closed fixture writer. It did
not establish coordinated drain on a team deployment, the owner's carry
list, performance on production data, an owner decision, or package retirement.

Review uncovered a gap in the effect restore ledger. It remembered reservations
and connector outcomes, but a cancellation before dispatch and a refusal with
no connector call could disappear across restore. We retained those two
monotone decisions in separate records, kept the original ledger readable, and
checked the addressed request at each durable step. Startup checked the whole
ledger. Two consecutive restores of a snapshot taken before cancellation and
refusal left the sink with zero repeat sends. A non-idempotent request that
reached a sink which then returned an invalid response finished as unknown.
The primary discarded completed payloads and retained the fingerprint and
owner needed for retries. The original reservation in the directory journal
still has a payload. A production retention policy remains open.

The private operator socket also exposed the pending event queue, active batch
size, durable receipt count, last batch, restore generation and unresolved
effects. A read-only SQLite snapshot supplied durable counts. A separate public
HTTP request for the same administrative endpoint returned 404.

The live Checklist gained an authored TSX presentation at lock revision 3.
We tested the offline transition on a copy of the interactive database and
then performed it on the stopped local host. Comparing every stored session,
row and receipt confirmed that all four sessions, 26 rows and 16 receipts
were unchanged. The execution digest was identical and the upgrade reported
zero rewritten rows. The active descriptor matched the newly compiled template.
Lunch Poll and Home subsequently acquired authored screens on the branch.
The tests compared the existing plan digests and exercised actual three-voter
interactions, profile defaults, and private-room navigation.

The CI lane for this work initially failed on a fresh Ubuntu worker while the
transition fixture was opening the original engine. Its SQLite FFI library was
already cached on the development machine. The workflow now calls the
repository's SQLite initialization task before starting the limited-network
rehearsal. The rehearsal itself only needs its loopback or private socket.
