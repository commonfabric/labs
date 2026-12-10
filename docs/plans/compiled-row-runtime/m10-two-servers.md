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
  - A server that presents no valid proof of its identity gets nothing. A
    lease names its grantee and resource, and another server cannot use it.
  - A revocation sent while a read, a pushed delta, or a fenced commit is
    in flight: the read after the revocation is acknowledged is refused,
    and a commit that relied on the revoked grant does not commit.
  - A lease that expires without renewal makes the mirror unreadable, and
    the reader sees a refusal and not stale rows.
  - A refusal, a missing source, and an unreachable server reach the reader
    as three different results, none of them empty.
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
- **Tests.** Records and bytes crossing for a query with two matches over
  10,000 rows are proportional to two, counted at the proxy.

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

### M10.6 The figures

- [ ] **Goal.** The server targets across servers, reported beside floors
      and beside the same operations on one server from M6.
- **Role.** The measurer.
- **Rules.** Compute time is reported apart from the injected delay, and
  round trips are counted at the proxy.

## Gate

- M10.1 passes with two and with four processes.
- The targets across servers hold.
- No test passes by running two servers in one process.
