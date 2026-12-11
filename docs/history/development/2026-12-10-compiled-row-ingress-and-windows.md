---
status: historical
created: 2026-12-10
archived: 2026-12-10
reason: "Local implementation record for ingress allocation, crash recovery and the first indexed board window."
---

# Durable identities and the first indexed Topics window

## Identity and retries

The playable host originally passed its client's retry UUID to the evaluator
as an allocation cause. That conflated two identities. Reusing a retry key for
a different verb could also collide with an existing receipt. The host now
matches retries by workload, instance, principal, verb and client key. A reused
key with different arguments on the same target receives 409. A different
target runs a new action. Existing receipts migrate transactionally with their
saved verb and reply. Earlier room links continue to resolve.

The host reserves a 64-bit ingress block before handing out numbers from it.
The primary file commits the upper bound first. An adjacent append-only SQLite
journal then commits the same bound. Startup reconciles a primary bound left
ahead by a crash and skips every previously reserved number. A single fixture
host multiplexes several logical spaces in one file. We used one allocator per
file and one secret per logical space. This gives each logical space unique
ingress numbers, with gaps. The 4,096-number reservation is an engineering
choice pending burst and wake measurements.

The row mint derives a 32-byte opaque identity from an HMAC-SHA-256 over a
versioned cause. The legacy fixture IR has one allocation site per creating
verb. We derive that site from the workload and verb and use ordinal zero.
Compiled handlers with multiple sites need their permanent field lock IDs and
per-site ordinals. The HMAC choice remains provisional for the burst target.

## Crash and restore

A parent killed a child process with the real store open at seven points:
after the primary reservation, journal reservation, assignment, row patch,
receipt, batch-log insert, and durable commit. Every recovery retained earlier
acknowledged rows. The second event was absent or fully durable. Retrying it
and then sending a new event produced exactly three committed filings. The new
ingress was above the killed process's reserved range.

A second process could not open the writer's database. An online SQLite backup
restored on the stopped host preserved the saved room, session, and retry
receipt. The restore raised the generation. Creating a room afterward issued an
ingress above a reservation that had been made after the backup. Replacing the
file and its current journal together with stale copies would invalidate the
reservation guarantee. The restore command requires the current journal and a
matching database identity.

This trial exercises ingress after restore. A production restore also needs
journal reconciliation for grants, revocations, claims and remote effects before
opening the restored space. Process kills are different from pulling power.
The reference machine's stable-media qualification remains open.

## Indexed board and event reads

The Topics view already had a limit of 50, yet the host decoded every topic
before asking the evaluator which 50 to return. The verifier now exposes a
sufficient set of source windows for views made entirely of unfiltered public
row selections. SQLite provides the top rows from a complete ordered index,
with the row key as the tiebreaker. The ordinary evaluator projects the returned
rows. Plans with unsupported filters, restricted rows or prediction snapshots
retain full readback semantics. The board still reads all its public references.

At 100, 1,000 and 10,000 topics, the indexed statement returned 50 rows,
used 360 SQLite VM steps, performed zero full-scan steps and required zero
sort operations at each size. The resulting board agreed with independent full
recomputation at every size after reopening, including equal sort keys. These
counts describe that statement. Physical page reads and private visibility
classes still require separate measurements.

Event handlers also used to load a whole space and compute its view before
the writer used the resulting patches. The writer now binds the verified
handler to the current transaction. Key operations seek the requested row and
scan operators read their requested relation. The evaluator checks the loaded
rows, stages writes, overlays them on later reads in the same event, and emits
the net patches. The browser's snapshot evaluator remains the comparison path.
