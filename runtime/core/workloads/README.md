# Compiled row workload fixtures

Cargo compiles the four [workload sources](../../../row-patterns/playable/) and
embeds their plans in the server. The native evaluator verifies each plan with
its existing SQLite digest. Initialization applies its embedded public synthetic
seed through the evaluator. Home profile, room settings, and room chat instances
are actor-scoped. Use synthetic values throughout this service, including
actor-scoped settings. Roles stand for local fixture grants. They do not
establish real grants, clearance, or profile links.

| Plan         | Seed                                            | Executable behavior                                                                                                                                                                                                                                                                                           |
| ------------ | ----------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `lunch_poll` | Ten options, no participants or votes           | Writer joins as their authenticated actor. For a joined actor, a vote is keyed by actor and option. A different color replaces it. The same color removes it. Every viewer gets the same three-color tally and their own marks. The native ranking sorts by red ascending, green descending, then seed order. |
| `fabrichat`  | One empty room                                  | Writers send a message with an engine-derived ID and can reply to an existing root in that room. Readers get the same authored rows in submission order.                                                                                                                                                      |
| `home`       | The General room, no profile or room selections | A writer edits their own profile, creates personal rooms, and selects a room in their directory. The shared `general` selection names the default FabriChat fixture. A created room opens an actor-scoped FabriChat instance.                                                                                 |
| `topics`     | Empty board with last number zero               | Writers file topics with a nonblank trimmed title. The counter and topic advance together. The latest 50 filings use descending number order. A topic author can add an explicit, idempotent reference between distinct topics on this public board.                                                          |

## Verification

Run from the repository root:

```sh
cargo build --locked --manifest-path runtime/core/Cargo.toml \
  -p commonfabric-core-engine -p commonfabric-row-server
deno run --frozen \
  --allow-run=runtime/core/target/debug/commonfabric-core-engine,runtime/core/target/debug/commonfabric-row-server \
  runtime/core/workloads/check-native.ts \
  runtime/core/target/debug/commonfabric-core-engine \
  runtime/core/target/debug/commonfabric-row-server
```

The checker reads the server's embedded plans through its print command and
drives the native evaluator as two writers and a reader. Its permissions cover
only those two executables. The Lunch Poll participants join in the checker, so
a fresh store has no preset roster or marks. The checker maintains a fresh
trusted snapshot per fixture by applying only the returned native patches. Its
assertions cover visible results and explicit event refusal. The separate
[HTTP acceptance test](../server/tests/http_acceptance.py) drives the native
server and verifies readback after a SQLite reopen.

## Generated Lunch Poll acceptance

After building the server and the WebAssembly worker as described in the
[core README](../README.md), run this command from the repository root:

```sh
python3 -B runtime/core/server/tests/lunch_poll_generated.py \
  runtime/core/target/release/commonfabric-row-server
```

This local M3.1 check drives ten voters over ten options and checks three
viewers, including a viewer opening the read path during the sequence. It
recomputes the tally, rankings, and each viewer's own marks solely from the
accepted gestures. It checks actor binding, pre-join refusal, a second option
after reopening the database, and delivery of the original event ID after
reopen. Use `--seed` to replay a generated sequence.

The current check covers HTTP reads of the public fixture. It leaves labeled
paired worlds and fuel observations, voter removal, grant revocation, batch
equivalence, WebAssembly parity, and browser subscription delivery to their
corresponding verification paths. The
[queued vote test](../server/src/store/lunch_batch_tests.rs) compares 100
envelopes against serial submission and replays accepted and refused receipts
after reopening the database.

## Scope relative to the original patterns

- [Lunch Poll](../../../patterns/apps/lunch-poll/main.tsx) joins by a verified,
  resolved profile. It uses a shared clock and day-specific vote rules. This
  fixture uses the authenticated actor as a stand-in for a fixed profile and a
  single fixed day. Daily rollover, profile lookup and badges, host claims,
  option changes, administrative reset, visits, and legacy votes are outside the
  fixture.
- [FabriChat](../../../patterns/system/fabrichat/room.tsx) has profile and
  room-specific authorization, distinct room types, thread windows, quotes,
  files, reactions, badges, profile switching, edits, and deletion. This fixture
  exercises an append-only single room with flat replies. It projects root and
  reply rows together and carries the root ID for the browser to present thread
  membership. The engine derives the row key from the authenticated actor and
  the request ID. The root supplied in a reply must already name a root in that
  room.
- [Home](../../../patterns/system/home/home.tsx) provisions private spaces and
  resolves protected profile links through host mechanisms. The fixture scopes
  editable profile scalars, a personal room directory, and the selected room by
  the current actor. The host checks the room against that directory before
  opening an actor-scoped Chat store. This local route binding covers personal
  rooms in the fixture. Production provisioning and membership changes require
  their own authority.
- [Topics](../../../patterns/apps/topics/main.tsx) maintains a numbered member
  index and orders cards by activity. This fixture has only filing activity in
  its board sort, and can show same-board reference edges between public topic
  IDs. [Production backlinks](../../../patterns/apps/topics/topic.tsx) carry
  links and require the original read and policy semantics. Replies, private
  backlinks, mentions in prose, retractions, and production policy enforcement
  are outside this fixture.

These fixtures exercise plan execution and user-visible behavior on small
synthetic stores. Qualification for the reference benchmarks requires the
documented authorization, durability, sizes and endpoint conditions in
[Module 01](../../../docs/specs/compiled-row-runtime/01-targets-and-measurement.md).

## Matched offline storage comparison

From the repository root, build the server and comparison runner, then pass a
new output directory outside the checkout.

```sh
cargo build --locked --release --manifest-path runtime/core/Cargo.toml \
  -p commonfabric-row-server -p commonfabric-core-floors --example matched-storage --bin commonfabric-row-server
python3 runtime/core/workloads/run-matched-storage.py \
  runtime/core/target/release/commonfabric-row-server \
  runtime/core/target/release/examples/matched-storage /path/to/paired-results
```

The comparison opens disposable SQLite databases. Both arms replay the same
compiled handlers with the same actor roles and identical SQLite WAL FULL and
fullfsync settings. One arm stores rows with relation and key indexes and the
other stores one encoded document per entity indexed only by ID. The runner
checks event patches and every timed projection against a full recomputation. It
also checks the refusal code for a reader's write and the absence of the
author's private Home profile for observers. The Topics projection keeps its
50-topic window while the seed grows from 100 to 10,000 topics. Add
`--topics-pressure-size 50000` for a separate 50,000-topic run.

The script writes paired raw samples, machine and build metadata, and a summary.
Commit hooks count commits. The report leaves OS sync calls, stable media,
complete CFC, host admission and journaling, cold parking, browser delivery, and
the current-runtime control outside this comparison.
