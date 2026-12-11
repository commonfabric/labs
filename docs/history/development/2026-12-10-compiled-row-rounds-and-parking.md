---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record the populated poll carry, room and topic upgrades, and the first bounded cache for parked public views."
---

# Carrying the live poll into a dated round

The original demo held 17 visible marks without a date. Excluding those rows
from the first dated round emptied both participants’ ballots. The stopped
upgrade instead carried each visible mark into round zero for the date of the
switch. It kept the original issuer, key and undated source row. A side table
recorded the carry. No historical cast timestamp could be recovered. A reset
or a later local date ended the carried round. The server recorded the first
admitted day for retries. The demo used America/Los_Angeles so its shared date
changed at local midnight. Separate test polls in Tokyo and Los Angeles
exercised daylight-saving transitions, a backwards clock and restore.

The operator rehearsed the switch on a copy, stopped the old server, and kept
the database and restore journal before the live upgrade. Comparisons covered
all 17 active ballots and their issuers, 4,258 stored rows, 28 receipts, 22
sessions, 4,222 archive entries, and the shared room and membership tables. All
four workload screens reopened. A reader over tailnet HTTPS saw the configured
date and ten poll options.

FabriChat gained reactions and edits on roots and replies. Local writers could
attach a file to a message they had already sent. Both user gestures and direct
reads checked current room membership. The local upload did not reproduce the
original attachment-only composer, external file pointers or production
profile authority. Home split profile selection and room navigation into
separate tabs. A Topics author could edit the title and body at the same
address. Archived authors had no corresponding local credentials. Their
imported content stayed immutable.

The server previously retained prepared public views until a write or restart.
The local cache held a view while a writer subscription needed it, packed it
after disconnect, and evicted parked entries by age or least recent read.
Its limits were 30 seconds and 8 MiB per space. A separate process counted
allocator requests around the cache with one 512 KiB row and its projection.
Relative to the idle cache after its first lock, the active state held
1,053,247 bytes and the parked state held 1,049,882. Expiry, revision
invalidation and budget eviction followed by clearing the remaining entry all
returned to baseline. Dropping the space also released the 168-byte empty
cache. This probe covered shared public views. General rule consumers,
incremental catch-up after writes, and history-floor recovery still needed
qualification.

The tracker counted each numbered work package once, including nine in the
parallel language lane. Its visual categories represented demonstrated local
behavior, a working subset, open work, and a dependency on the owner or
deployment. Package counts did not estimate engineering time or grant
production acceptance.
