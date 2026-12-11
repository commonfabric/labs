---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Record how the compiled fork handled Lunch Poll visit snapshots, mirror expiry, recipient restore and local write pressure."
---

# Recording a lunch visit and recovering peer delivery

Lunch Poll’s original host controls and statistics tested an important
distinction. A visit to Noodles with one yellow vote counted that vote.
A red vote for a different restaurant did not count toward the visit.
The compiled handler read the current poll day and round, resolved the chosen
option ID and stored its title and three totals in the same transaction. A
later correction to the menu or reset of the poll left the visit unchanged.
Two Chromium contexts in different device timezones saw the same visit date.
Only the current host could record or remove an entry.

The local history showed eight recent entries and admitted up to 200. At
capacity, the host had to remove an entry. The original rolling eviction,
backdating, free-text visits, complete attributed ballots and cumulative place
rankings remained open. The version-six artifact stayed available for populated
stores. Rehearsals checked its ballots and event receipts after the upgrade and
checked a new visit receipt after removing the visit and reopening the store.

The comparison of authored JavaScript, native execution and WebAssembly also
revealed a hole in the preceding FabriChat test. The fixture lacked the public
placement relation and the sender's private checkbox relation. A viewer's
private collection had to behave as a keyed collection with visibility limited
to that viewer. The comparison exercised a private setting followed by both a
thread-only reply and a reply shown in the main conversation.

## Recovery and local load

Two native hosts rehearsed a destination commit with its acknowledgment held
in transit. Restoring the destination to an older snapshot rolled back the row
and preserved the historical receipt. Withdrawing the grant kept the source
event pending. Reinstating it confirmed the prior outcome without recreating
the row. A fresh event still committed. In a separate four-host trial, removing
the grant during a fenced event's confirmation left the target free of a row,
receipt or recorded basis for that event.

A mirror could keep expired rows in memory while a TLS connection waited for a
frame. The old binary failed a test that held back the source response and
issued no browser read. An independent lease check dropped the rows after
2.014 seconds in the four-host trial. The public grant fixture used files. An
issuer removing and re-adding a grant between observations could not produce a
durable record of those two changes. Ordered grant issuance and protected
cross-host data remained open.

The combined WAL test committed 100,000 individually durable events without
pacing. Two continuous managed readers completed 350,374 requests in 624.44
seconds. The peak sampled WAL was 8,441,912 bytes and all 100,000 receipts
were present. The final passive checkpoint backfilled all 997 frames. Writer
p95 was 13.83 ms and the slowest commit took 591.58 ms. The longest reader
wait for a pressure gate was 293.72 ms. The 100,000-event run had no uncapped
control at the same scale, and this shared machine did not qualify reference
hardware or stable media.

The online layout transform additionally inverted a typed Boolean field in
512 rows through an interrupted migration. Reopen retained the earlier
receipt and the transformed values. The operation reused the Integer
transform's backfill, catch-up and cutover. Other field transformations and
protected upgrades remained open.
