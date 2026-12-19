---
status: historical
created: 2026-12-09
archived: 2026-12-19
reason: "Implementation plan for the compiled row runtime at cutover."
---

# M10 Two servers

Milestone 10 of [the implementation plan](README.md). It extends reads,
rules, and commits across spaces to spaces held by different server
processes: authenticated servers, mirrors under leases, pushed deltas,
remote stages of a query, the freshness fence on a commit, and revocation.

Workload: "Two servers" in
[Targets and measurement](../../../specs/compiled-row-runtime/01-targets-and-measurement.md#workloads):
two server processes with an injected round trip, a mirror, a pushed delta,
a read across 20 remote spaces, a fenced commit, and a revocation racing
each.

Specification:
[Across spaces and servers](../../../specs/compiled-row-runtime/12-across-spaces-and-servers.md).

Needs: Gate A. Mirrors are built as their row of
[Rulings needed](../../../specs/compiled-row-runtime/08-labels-and-policy.md#rulings-needed)
proposes, and marked.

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
    allowance, no read succeeds once the source's clock reaches the
    lease's expiry, a read at that instant included (XSPACE-21).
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
  - Across four processes, a 3-server derived chain refuses cycles and
    17th hops via `visited_path` and `max_upstream_hops` (XSPACE-62), a
    4-server diamond coalesces sub-window skew by causal origin within an
    arrival-relative `16 ms` window without holding a delta past `16 ms`
    plus one frame tick when a peer is paused (XSPACE-63), a
    parked space's server-level `RuleWatch` wakes and runs its rule once
    including across a peer reconnect (XSPACE-64), and a stored row labeled
    with a remote `Space(C)` evaluates under a per-principal role lease with
    no roster leak, fails closed without a current lease, and fences
    dependent commits (XSPACE-65, T-XSPACE-18).
- **Done when.** Each fails for the reason it states.

### M10.2 Server identity and the wire

- [ ] **Goal.** Servers authenticate each other with the existing identity
      formats, maintain directory `RuleWatch` registrations for parked
      cross-server rule consumers across peer reconnects (XSPACE-64), and
      encode every message between servers (XSPACE-18) as bytes in a
      versioned encoding. Nothing is passed by reference.
- **Read first.** Across spaces and servers: transport between servers.
  [Server host](../../../specs/compiled-row-runtime/11-server-host.md):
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
- **Needs.** Nothing more. The row on mirrors has no ruling and is built
  as proposed.
- **Read first.** Across spaces and servers: "Mirrors and leases",
  "Chains, diamonds, parked rules, and membership across servers",
  "Revocation".
- **Files owned.** `runtime/core/exec/src/mirror/`.
- **Rules.** A lease is issued to the grant's grantee for the grant's
  resource, with the ceiling the source decides. Chained mirrors propagate
  `visited_path` and `max_upstream_hops` to refuse cross-server cycles and
  chains past 16 hops (XSPACE-62), coalesce diamond waves in an
  arrival-relative `16 ms` window, with delivery on the next frame tick
  after the sibling mirror reaches the origin position or the window
  expires, bounding the hold to `16 ms` plus one tick (XSPACE-63),
  and serve remote `Space(C)` checks from per-principal role leases without
  exposing the member list (XSPACE-65). A read for display may
  rely on a mirror within its lease. What a commit has to verify again is
  what the specification proposes, marked for the ruling.

### M10.5 The freshness fence

- [ ] **Goal.** A commit that read a mirror or relied on a remote
      `Space(C)` role lease (XSPACE-65) names the positions it relied
      on, and the source confirms them before the commit is acknowledged.
- **Read first.** Across spaces and servers: "Two commits", the fence.
- **Files owned.** The fence in `runtime/core/store/`.
- **Tests.** M10.1's revocation cases, and T-CALL-14's live remote-fence
  refusal and retry. A fence that fails leaves nothing written but the
  event's outcome.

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
