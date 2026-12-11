# M10 Two servers

Milestone 10 of [the implementation plan](README.md). It extends reads,
rules, and commits across spaces to spaces held by different server
processes: authenticated servers, mirrors under leases, pushed deltas,
remote stages of a query, the freshness fence on a commit, and revocation.

Workload: "Two servers" in
[Targets and measurement](../../specs/compiled-row-runtime/01-targets-and-measurement.md#workloads):
two server processes with an injected round trip, a mirror, a pushed delta,
a read across 20 remote spaces, a fenced commit, and a revocation racing
each.

Specification:
[Across spaces and servers](../../specs/compiled-row-runtime/12-across-spaces-and-servers.md).

Needs: Gate A. Mirrors need the ruling on that row of
[Rulings needed](../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed).

## Why this is tested between processes

A model of several servers inside one process passes objects by reference,
runs "parallel" calls one after another, and cannot have a message in
flight when a grant is revoked. Every test here runs at least two server
processes that share nothing but a socket, with the delay proxy of M0
between them, and the harness can hold a message between send and receipt.

## Work packages

M10.1 first. M10.2 and M10.3 at the same time. M10.4 and M10.5 need both.
M10.6 last.

### M10.1 The two-process harness and its tests

- [ ] **Goal.** A harness starts two or more server processes with separate
      keys and stores, connects them through the delay proxy, and can pause
      and release individual messages.
- **Role.** Tester.
- **Files owned.** `runtime/core/tests/two_servers/`.
- **Tests to write.**
  - A mirror read equals a direct read of the source at the mirror's
    position, for each viewer class.
  - A parked view over a mirror is not returned as current after the
    mirror's position advances (VIEW-31, VIEW-32).
  - A server that presents no valid proof of its identity gets nothing. A
    lease names its grantee and resource, and another server cannot use it.
  - A revocation sent while a read or a pushed delta is in flight: after
    the revocation is acknowledged the reader is shown nothing from the
    mirror, a delta that arrives afterward is discarded, and a view over
    the mirror is computed again as unavailable.
  - A revocation that races a fenced commit, in both orders. A commit
    whose confirmed position precedes the revocation is admitted. A commit
    that would be confirmed after the revocation is refused (T-XSPACE-9).
  - A lease that expires without renewal removes the mirror's rows, and the
    reader sees the source as unavailable and not stale rows. With the
    reading server's clock set behind the source's by the whole skew
    allowance, no read succeeds after the source's clock passes the
    lease's expiry (XSPACE-21).
  - A source that refuses reaches the reader as a refusal. A missing
    binding, a space that does not exist, a lapsed lease, and an
    unreachable server each reach the reader as unavailable. Neither result
    is zero rows, and the reader can tell a refusal from unavailable
    (XSPACE-1, T-XSPACE-1).
  - A read across 20 remote spaces sends its requests concurrently, counted
    at the proxy.
  - Per-field integrity and provenance survive the crossing.
  - A pushed delta lost in transit is detected and repaired from the
    change index.
- **Done when.** Each fails for the reason it states.

### M10.2 Server identity and the wire

- [ ] **Goal.** Servers authenticate each other with the existing identity
      formats. Every message between servers is bytes in a versioned
      encoding. Nothing is passed by reference.
- **Read first.** Across spaces and servers: transport between servers.
  [Server host](../../specs/compiled-row-runtime/11-server-host.md):
  "Transport", "Sessions".
- **Files owned.** `runtime/core/server/src/peers/`.
- **Rules.** Signatures use `@commonfabric/identity`'s formats. A message
  authentication code keyed by a public value is not a proof.

### M10.3 Remote stages and pushdown

- [ ] **Goal.** A query whose source is on another server sends its
      parameters and requested fields there and receives rows, labels, and a
      position.
- **Read first.** Across spaces and servers: "Pushdown", "Contracts at
  binding", "Labels across a boundary".
- **Files owned.** `runtime/core/exec/src/remote/`.
- **Tests.** T-XSPACE-4. With two matching rows held fixed, the same bound
  query runs against a source of 100 rows and of 10,000 rows. Rows read at
  the source, records crossing, and bytes on the wire, counted at the
  proxy, are the same at both sizes.

### M10.4 Mirrors and leases

- [ ] **Goal.** A reader that subscribes to a remote view holds a mirror of
      its rows under a lease, kept current by pushed deltas, for as long as
      it has a consumer.
- **Needs.** The ruling on mirrors.
- **Read first.** Across spaces and servers: "Mirrors and leases",
  "Revocation".
- **Files owned.** `runtime/core/exec/src/mirror/`.
- **Rules.** A lease is issued to the grant's grantee for the grant's
  resource, with the ceiling the source decides. A read for display may
  rely on a mirror within its lease. What a commit has to verify again is
  what the ruling says.

### M10.5 The freshness fence

- [ ] **Goal.** A commit that read a mirror names the positions it relied
      on, and the source confirms them before the commit is acknowledged.
- **Read first.** Across spaces and servers: "Two commits", the fence.
- **Files owned.** The fence in `runtime/core/store/`.
- **Tests.** M10.1's revocation cases. A fence that fails leaves nothing
  written but the event's outcome.

The native peer test holds the target's encrypted freshness request at
the relay, withdraws the grant on the source, then releases the request.
The target receives a refusal and records neither a row nor a receipt
nor a remote basis for that event. The mirror then returns a refusal,
while an independent viewer still reads the same source position. A
previously admitted event keeps its recorded basis after withdrawal.
This fixture withdraws an operator grant from local configuration. It
does not establish a durable revocation position, race an already signed
confirmation against withdrawal, or qualify confirmation expiry and
consuming authority.

The public mirror host checks lease expiry every 100 ms independently of
its push socket. The four-host fixture withdraws the grant while the relay
holds source replies, observes eviction while the consumer makes no read,
drops the held connection, and checks refusal on the next read. One local
run evicted the cached rows 2.014 seconds after withdrawal. Allocator
usage, deployment lease length, and clock-skew qualification remain open.
A durable grant
transition needs an ordered change at the authority. The fixture's export
file has no such operation, and reads cannot detect a remove/re-add that
happened entirely between checks. Protected mirror authority remains
gated on the label ruling.

### M10.6 The figures

- [ ] **Goal.** The server targets across servers, reported beside floors
      and beside the same operations on one server from M6.
- **Role.** The measurer.
- **Rules.** Compute time is reported apart from the injected delay, and
  round trips are counted at the proxy.

The public two-commit mTLS rehearsal uses two independent databases and a
relay that holds the target acknowledgment after commit. After killing
both hosts, the fixture restores the target to an earlier snapshot.
The restored target keeps the inbox receipt byte-for-byte and exposes
the older ordinary rows. With the exact source-generation grant
withdrawn, the sender's outcome remains pending. Restoring the grant
lets the sender confirm the historical outcome without recreating the
rolled-back row. A fresh event commits normally on the restored target.
The same fixture verifies source restore fencing and current target
writer refusal.

A three-host rehearsal restores source rows and one of two destinations
from different checkpoints. The source advances to generation 2, and its
destinations reach generations 3 and 1. Both read mirrors require current
signed viewer statements and resume at the restored source position.
A second destination restore preserves its generation floor and its original
inbox receipts. Operators regrant rule admission to each destination for the
source's new generation. The later destination processes two events in source
order while the first destination's grant still refuses delivery. Restoring
the first grant lets it process the same two source positions in order.
The source records a separate acknowledgment for each fresh delivery. An inbox receipt does not recreate rows rolled back by restore.

Atomic rollback across hosts, protected label translation, and deployment
performance targets remain open.

## Gate

- M10.1 passes with two and with four processes.
- The targets across servers hold.
- No test passes by running two servers in one process.
