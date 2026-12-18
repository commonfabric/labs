# Harness targets and conformance

Module 29 of [the runtime](README.md). It states what
[the agent harness](26-agent-harness.md) is held to: how much time and
memory the harness itself may take, how a figure is taken, and the kit of
tests that decides whether an implementation conforms to
[the agent harness specifications](../agent-harness/README.md) and to
modules 26 to 28. Review it with knowledge of performance work and of
testing.

## Scope

In scope: the definition of harness time, the targets, their conditions,
controls and floors, the conformance kit, the scripted gateway, scenarios,
the map from each clause of the contract to the test that checks it, and
the gate.

Out of scope: the targets of the engine
([Targets and measurement](01-targets-and-measurement.md)), the rules every
test follows ([Verification](14-verification.md#rules-every-test-follows),
which apply here unchanged), and the quality of a model's answers, which no
test here measures.

## Design

### Harness time

A model request takes seconds, and the harness does not decide how long.
What the harness decides is the time it adds: between a model's response
and the next request, around each tool call, and before the first request.

- **HTEST-1.** _Harness time_ is the elapsed time of a span, less the time
  the harness spent waiting on a model gateway, on a server of the engine,
  on a tool endpoint, and on a `runsc` command. The kit takes each wait
  outside the harness: the scripted gateway, the row server, and the kit's
  tool endpoint each record when a request arrived and when its response
  left, and the kit installs a wrapper as the configured `runsc` command
  that records when it started and when it exited. The harness does not
  report its own time, as
  [TGT-5](01-targets-and-measurement.md#how-a-figure-is-taken) requires of
  counts.

### Targets

The [harness lane](../../plans/compiled-row-runtime/harness-lane.md)
measures these targets on the reference machine.

- **HTEST-2.** Each figure is harness time unless it says elapsed. A
  _step_ here is a model's response of 4 KiB with one call of a tool of
  the kit's endpoint that only reads and returns 10 KiB, through to the
  next request leaving, in a session whose context holds 256 KiB.

  | Operation | Median | p95 |
  | --- | --- | --- |
  | `describe` with no profile, from the start of the process to its exit, elapsed | 10 ms | 25 ms |
  | `run`, from the start of the process to the first model request leaving, through the sync of AGENT-7, with a profile whose providers connect to nothing | 10 ms | 25 ms |
  | The same with the Fabric provider: an engine session opened and the session's instance described | 12 ms | 30 ms |
  | One step, with the store on a file system whose sync returns at once | 1 ms | 3 ms |
  | One step, with its two syncs | 5 ms | 12 ms |
  | A tool call's share of a step: resolving handles, the gate, the request to the endpoint, the check of the label, substitution, and the event | 0.3 ms | 1.5 ms |
  | A command in a terminal that is already running | 1 ms | 4 ms |
  | A call of a verb through the Fabric provider | 0.3 ms | 1 ms |
  | Encoding and writing a model request's body, for each MiB of it | 2 ms | 5 ms |
  | A stored event, from durable to written to a caller that follows | 0.2 ms | 1 ms |
  | Sending 10,000 stored events of 1 KiB to a caller that follows from the start, elapsed | 100 ms | 250 ms |
  | `serve`, from the start of the process to accepting connections, with 1,000 stored sessions of which 10 had a run in flight, elapsed | 50 ms | 150 ms |
  | One step with its two syncs, while 100 sessions each run steps without pause against a gateway that responds at once | 12 ms | 20 ms |

  All 100 sessions share one SQLite WAL writer with
  `PRAGMA synchronous = FULL`. The measured read step includes both crash
  recovery barriers of AGENT-46. The writer makes the response durable
  before the tool starts and the outcome durable before the next model
  request. One sync can serve multiple waiting sessions.

- **HTEST-3.** Memory, as the resident set of the process:

  | State | Limit |
  | --- | --- |
  | `describe` at its exit | 10 MiB |
  | `serve` with no session | 20 MiB |
  | Each open session with no run in flight and its providers closed (TOOL-1), added to the above | 64 KiB |
  | Each run in flight, added to the above | 4 MiB and twice the size of its largest model request |

  A session with no run in flight holds none of its context in memory.
- **HTEST-4.** Counts of work, each fixed by the design:

  | Count | Value |
  | --- | --- |
  | Syncs a step waits for | One for the response, one for each call that is not a read, and one for the step's other outcomes (AGENT-46) |
  | Bytes the store writes, averaged over 100 steps | At most four times the size of those steps' events (AGENT-45) |
  | Times a model request's body is encoded | Once for each request sent |
  | Events read from the store to start a turn | Those since the session's last replacement of context, once |
  | Rows the store reads to send one new event to a caller that follows | One |

  Every figure of HTEST-2 other than the request's body, and every count,
  depends on the size of the context and not on how many steps or turns
  the session has had or on how many sessions the store holds. Each is
  the same, within the spread of the measurement, as a session grows from
  10 steps to 2,000 with its context held at 256 KiB by replacement, and
  as the store grows from 10 sessions to 10,000.

### How a figure is taken

- **HTEST-5.** The rules of
  [How a figure is taken](01-targets-and-measurement.md#how-a-figure-is-taken)
  apply: a figure names where it starts and where it ends (TGT-2), delay
  is injected on a socket between processes (TGT-4), counts are taken
  outside the code under test (TGT-5), and a 95th percentile is taken from
  at least 300 samples (TGT-6). In addition:

  - The binary is a release build, started as a deployment starts it.
  - The gateway is the kit's scripted gateway in another process, which
    returns each response with no delay of its own.
  - The engine's server is a real server in another process on the same
    machine, with CFC enforced.
  - The session's mode is `enforce-explicit`, and its store is a file whose
    sync reaches stable media.
  - A figure that includes a sync is judged on the server machine the
    implementation plan names, on Linux. A figure from another machine is
    reported as taken on other hardware
    ([Reference hardware](01-targets-and-measurement.md#reference-hardware)).

- **HTEST-6.** A control is today's harness, at one commit, in the same
  scenario and against the same scripted gateway, under the conditions of
  HTEST-5, for each operation it has a counterpart for
  ([TGT-40](01-targets-and-measurement.md#controls)). The record lists the
  operations it has no counterpart for.
- **HTEST-7.** A floor is the same operation written by hand in Rust with
  no harness ([TGT-18](01-targets-and-measurement.md#floors)): a process
  that starts and exits, one appended row with one sync, a JSON document of
  a stated size encoded once, a command started with `runsc exec` in a
  running container, and one request and response on a local socket. Every
  figure is printed beside its floor, and one more than five times its
  floor is investigated before anything is built on it (TGT-19, TGT-20).

Two figures were taken before this module was written (G-081): starting
today's harness and printing its capabilities took 0.43 to 0.49 s and 190
to 196 MiB on four runs after the first, on a developer's machine. They
are not controls under HTEST-6, and they show only roughly how large the
controls will be.

### The conformance kit

Of the 296 test files of today's harness, 12 start a process (G-091). The
others import the implementation, so they cannot check another one. The
kit is the set of tests that can.

- **HTEST-8.** The kit drives a harness binary through its commands and the
  control protocol, and through nothing else. It observes four things: the
  bytes of every request the scripted gateway received, the requests its
  tool endpoint and its browser host received, the rows of the engine's
  server, and the export. It links the records crate and no other crate of
  the harness. A test that needs a harness with a defect built in runs a
  binary built with that defect.
- **HTEST-9.** The _scripted gateway_ is a server that speaks each wire
  format of AGENT-21. A scenario states the response to each request in
  turn, and a response may take values from earlier requests, such as a
  handle the harness minted. The gateway records every request whole. A
  request the scenario did not expect fails the scenario. A scenario that
  injects a restart expects the request that was in flight a second time.
- **HTEST-10.** A _scenario_ is a file: a profile, the fixtures of the row
  server and of the sandbox, the prompt parts with their roles, the script of
  the gateway, faults to inject, and expectations. An expectation is about what
  the model was shown, an event, a row, a file of the export, or the processes
  left running. A scenario lists the clauses and the requirements it checks. The
  kit is a surface of RUN-26: its driver writes a configuration that names the
  kit's surface and the subjects of the scenario, and gives each direct command
  a capture identifier of its own. A scenario can also send a part that states
  the role of a direct command and has no evidence.
- **HTEST-11.** Every clause of the agent harness specifications and every
  requirement of modules 26 to 28 is listed by at least one scenario, or the map
  of [Coverage of the contract](#coverage-of-the-contract) states which reading
  of the source or of a document checks it. A script reads the clauses, the
  requirements, and the scenarios, and fails when one has neither. Until the
  cutover, a list in the kit names each clause and requirement for which a later
  work package still owes a scenario, with that package. An entry can stand
  beside scenarios that check part of what it names, and so can a stated other
  check, which then says which part it checks. The script fails on a clause or
  requirement that has no scenario, no stated other check, and no entry, and the
  [gate](#the-gate) requires the list to be empty.
- **HTEST-12.** Every claim about what a model is not shown is tested in
  two worlds that differ only in the value that is to stay hidden. The
  requests the scripted gateway received are compared byte for byte, as
  [the paired-worlds test](14-verification.md#the-six-tests) compares
  observations. Before the comparison, each identifier the harness minted
  for the run and each time is replaced by its order of first appearance,
  so two runs that differ only in those compare equal. The harness reports
  the identifiers it minted, and the kit replaces no other value. The two
  worlds differ in exactly one value, and that value is neither a time
  nor of the form of an identifier.
- **HTEST-13.** The audit (RUN-19) runs on the export of every scenario and
  passes, or reports the defect the scenario injected.
- **HTEST-14.** Scenarios are in three tiers. The first needs no sandbox
  and runs for every pull request, on Linux and on macOS. The second needs
  a real `runsc` and runs where one is installed. The third checks each
  gateway adapter against recorded traffic of its model service. No tier
  calls a model.
- **HTEST-15.** For every scenario of the first tier, the kit kills the harness
  at each stored event's boundary in turn, restarts it, and lets the run resume.
  The final rows, the effects each tool had, and the export are those of the run
  that was not interrupted, apart from the outcomes AGENT-47 marks as
  interrupted. Where a prompt part arrives during a model request, the request
  that first shows it may differ.
- **HTEST-16.** An expectation about a request is stated over the request
  as the model service's format defines it, with identifiers and times
  left out. A scenario that states a behavior today's harness also has is
  marked so, and holds for today's harness under a table that maps each
  tool name that changed. The table is part of the kit.
- **HTEST-17.** The conformance statement that
  [the conformance document](../agent-harness/03-conformance.md) requires is
  written from the kit's result: the classes claimed, the scenarios behind
  each clause, and each deviation with its owner and the condition for
  removing it (AH-DIAG-3).

### Coverage of the contract

The agent harness specifications hold 83 clauses. The table gives, for
each, the requirement of modules 26 to 28 that holds it and the test that
checks it. The script of HTEST-11 checks this table against the scenarios.

| Clause | Held by | Checked by |
| --- | --- | --- |
| AH-INV-1 | AGENT-7 | T-AGENT-3 |
| AH-INV-2 | AGENT-7 | T-AGENT-3 |
| AH-INV-3 | AGENT-8, AGENT-50 | T-AGENT-4, T-AGENT-19 |
| AH-INV-4 | AGENT-6, RUN-14 | T-AGENT-3, T-RUN-14 |
| AH-INV-5 | AGENT-22 | T-AGENT-3 |
| AH-CAP-1 | RUN-2 | T-RUN-15 |
| AH-CAP-2 | RUN-2 | T-RUN-15 |
| AH-CAP-3 | RUN-2, RUN-6 | T-RUN-15 |
| AH-CAP-4 | TOOL-10, RUN-14 | T-RUN-14 |
| AH-LIFE-1 | AGENT-9 | T-AGENT-15, T-RUN-13 |
| AH-LIFE-2 | AGENT-46 | T-AGENT-12 |
| AH-LIFE-3 | AGENT-18, TOOL-25 | T-AGENT-15, T-TOOL-15 |
| AH-LIFE-4 | AGENT-10 | T-AGENT-16 |
| AH-LIFE-5 | AGENT-17 | T-AGENT-16, T-AGENT-12 |
| AH-LIFE-6 | AGENT-19 | T-AGENT-18 |
| AH-LIFE-7 | AGENT-19 | T-AGENT-18 |
| AH-TOOL-1 | TOOL-4 | T-TOOL-2, T-TOOL-4 |
| AH-TOOL-2 | TOOL-4, TOOL-30 | T-TOOL-2, T-TOOL-12 |
| AH-TOOL-3 | AGENT-51 | T-AGENT-17 |
| AH-TOOL-4 | AGENT-30, AGENT-55 | T-AGENT-7, T-AGENT-10 |
| AH-TOOL-5 | AGENT-14 | T-AGENT-17 |
| AH-TOOL-6 | AGENT-14 | T-AGENT-17, T-RUN-13 |
| AH-TOOL-7 | TOOL-11 | T-TOOL-12, T-TOOL-10, T-RUN-15 |
| AH-TOOL-8 | TOOL-43 | T-TOOL-13 |
| AH-TOOL-9 | TOOL-6 | T-TOOL-9 |
| AH-TOOL-10 | AGENT-32 | T-AGENT-8, T-AGENT-5 |
| AH-CONT-1 | TOOL-21 | T-TOOL-15 |
| AH-CONT-2 | TOOL-21 | T-TOOL-15 |
| AH-CONT-3 | TOOL-11, TOOL-31 | T-TOOL-12 |
| AH-CONT-4 | TOOL-24 | T-TOOL-15 |
| AH-CONT-5 | AGENT-52 | T-TOOL-15 |
| AH-CONT-6 | AGENT-39, TOOL-21, RUN-14 | T-AGENT-10, T-RUN-14 |
| AH-DEL-1 | AGENT-39 | T-AGENT-10 |
| AH-DEL-2 | AGENT-39, AGENT-44, RUN-13, RUN-2 | T-RUN-15 |
| AH-DEL-3 | AGENT-42 | T-AGENT-10 |
| AH-DEL-4 | AGENT-42 | T-AGENT-10 |
| AH-DEL-5 | AGENT-43 | T-AGENT-11 |
| AH-INT-1 | RUN-4 | T-RUN-3, T-RUN-4 |
| AH-INT-2 | RUN-3 | T-RUN-2 |
| AH-INT-3 | RUN-8 | T-RUN-3 |
| AH-INT-4 | RUN-5 | T-RUN-5 |
| AH-INT-5 | RUN-7, AGENT-18 | T-RUN-2 |
| AH-REF-1 | AGENT-35 | T-AGENT-8 |
| AH-REF-2 | AGENT-36 | T-AGENT-8 |
| AH-REF-3 | AGENT-37, AGENT-40 | T-AGENT-8, T-AGENT-10 |
| AH-REF-4 | AGENT-32 | T-AGENT-8 |
| AH-OBS-1 | AGENT-48 | T-HTEST-5 |
| AH-OBS-2 | AGENT-48, TOOL-27 | T-HTEST-5, T-TOOL-8 |
| AH-ART-1 | RUN-18 | T-RUN-9 |
| AH-ART-2 | AGENT-46, RUN-18 | T-AGENT-12, T-RUN-9 |
| AH-ART-3 | AGENT-52, RUN-18 | T-RUN-9 |
| AH-ART-4 | RUN-5, AGENT-47 | T-RUN-5 |
| AH-ART-5 | AGENT-47, RUN-25 | T-RUN-5 |
| AH-USAGE-1 | AGENT-23 | T-AGENT-20, T-HTEST-6 |
| AH-USAGE-2 | AGENT-43 | T-AGENT-11 |
| AH-USAGE-3 | AGENT-23 | T-HTEST-6 |
| AH-USAGE-4 | AGENT-23 | T-AGENT-20 |
| AH-USAGE-5 | AGENT-23 | T-AGENT-20 |
| AH-USAGE-6 | AGENT-23 | T-AGENT-20 |
| AH-DIAG-1 | RUN-23 | T-RUN-13 |
| AH-DIAG-2 | RUN-24 | T-RUN-13 |
| AH-DIAG-3 | HTEST-17 | A reading of the conformance statement |
| AH-DIAG-4 | AGENT-24 | T-AGENT-14 |
| AH-CFC-1 | AGENT-3, AGENT-30 | T-AGENT-2 |
| AH-CFC-2 | TOOL-8, TOOL-22 | T-TOOL-3, T-TOOL-7 |
| AH-CFC-3 | AGENT-50, RUN-26 | T-AGENT-19 |
| AH-CFC-4 | AGENT-30 | T-AGENT-7 |
| AH-CFC-5 | AGENT-49, AGENT-19 | T-AGENT-19, T-AGENT-18 |
| AH-CFC-6 | AGENT-27, TOOL-8 | T-AGENT-5 |
| AH-CFC-7 | AGENT-28 | T-AGENT-5, T-AGENT-6 |
| AH-CFC-8 | AGENT-54 | T-AGENT-19 |
| AH-CFC-9 | AGENT-29, AGENT-56 | T-AGENT-6, T-TOOL-16 |
| AH-CFC-10 | TOOL-9, TOOL-23 | T-TOOL-7 |
| AH-CFC-11 | AGENT-34 | T-AGENT-7 |
| AH-CFC-12 | AGENT-39, AGENT-55 | T-AGENT-10 |
| AH-CFC-12a | AGENT-40, AGENT-41, AGENT-55 | T-AGENT-10 |
| AH-CFC-13 | AGENT-42 | T-AGENT-10 |
| AH-CFC-14 | AGENT-33 | T-RUN-13 |
| AH-CFC-15 | AGENT-33, RUN-24 | T-AGENT-5, T-RUN-13 |
| AH-CFC-16 | AGENT-34, RUN-18 | T-RUN-9 |
| AH-CFC-17 | AGENT-34, RUN-10 | T-RUN-6 |
| AH-CFC-18 | AGENT-36, AGENT-38 | T-AGENT-8, T-AGENT-10 |
| AH-CFC-19 | AGENT-37, RUN-10 | T-RUN-6 |

### The gate

The harness replaces today's at the cutover only if all of these hold, and
a person decides:

- Every scenario of the three tiers passes, the script of HTEST-11
  finds no clause and no requirement without a check, and its list of
  what is owed is empty.
- The audit passes on every export.
- Every target of HTEST-2 and every limit of HTEST-3 holds, and every
  count of HTEST-4 holds at each size.
- The conformance statement lists no deviation without an owner and a
  condition for removing it.
- CFS and the console run against the binary with no import of the
  harness's source.

Missing the gate is a result. It is recorded under
`docs/history/development/`, and this specification is revised.

## Failure modes this design rules out

| Failure | Prevented by | Found by | Evidence |
| --- | --- | --- | --- |
| A harness's speed is reported with a model's time in it, and nothing can be compared | HTEST-1, HTEST-5 | T-HTEST-1 | G-084 |
| A figure is compared with one taken under other conditions or on another machine | HTEST-5, HTEST-6 | T-HTEST-1 | G-081 |
| A cost that grows with the length of a session is not seen because every test is short | HTEST-4 | T-HTEST-3 | G-082 |
| One process holds every transcript of every job in memory | HTEST-3 | T-HTEST-4 | G-083 |
| A second implementation cannot be checked because the tests import the first | HTEST-8 | T-HTEST-2 | G-091 |
| A clause of the contract has no test, and nobody knows | HTEST-11 | T-HTEST-2 | G-092 |
| A leak to a model is missed because the test read the harness's own account of what it sent | HTEST-8, HTEST-12 | T-HTEST-2 | G-053 |
| The rewrite changes a behavior nobody meant to change | HTEST-16 | T-HTEST-7 | G-091 |
| A test passes against a model's live answer one day and fails the next | HTEST-14 | T-HTEST-6 | G-091 |

## Tests

These are tests of the kit and of the targets. The tests of the harness's
behavior are in modules 26 to 28.

- **T-HTEST-1. The clock.** A scenario whose scripted gateway, tool
  endpoint, and `runsc` wrapper each delay by a fixed time reports the
  same harness time as the same scenario with no delay, within the spread
  of the measurement. A harness built to sleep for 5 ms in a step, for
  this test, is reported 5 ms slower.
- **T-HTEST-2. The kit catches a broken harness.** For each of a list of
  defects built into a harness for this test, at least one scenario fails:
  a label check skipped, a handle minted from text, an event sent twice, a
  withheld value included in a request, an event lost on reconnect, a
  process left after a cancel, evidence accepted from an unnamed surface
  ([VERIFY-17](14-verification.md#rules-every-test-follows)). The coverage
  script fails when a clause is removed from a scenario's list.
- **T-HTEST-3. Growth.** The figures and counts of HTEST-2 and HTEST-4 are
  taken at 10, 200, and 2,000 steps of one session and at 10, 1,000, and
  10,000 stored sessions, and each holds at every size.
- **T-HTEST-4. Memory.** The resident set is taken at each state of
  HTEST-3, with 1,000 open sessions and with 100 runs in flight, and is
  within the limits.
- **T-HTEST-5. An attachment does not change.** A scenario attaches a file
  to a model's context, then replaces the file in the sandbox, then
  resumes. Every later request carries the bytes first attached. An
  attachment of a type or a size outside the profile's bounds is refused
  before any of it is shown. This test needs a real sandbox.
- **T-HTEST-6. Adapters against recordings.** Each adapter, given the
  recorded traffic of its model service, yields the recorded messages and
  the recorded usage. A counter absent from a recording is absent from the
  result, and a count of cached tokens is neither added to nor taken from
  the count of input tokens.
- **T-HTEST-7. Behavior that is kept.** Each scenario marked as a behavior
  today's harness has passes against today's harness through an adapter
  and the table of HTEST-16, and the record lists the scenarios that are
  not so marked with the requirement that changes each.
- **T-HTEST-8. Interruption.** HTEST-15 holds for every scenario of the
  first tier, and a harness built to skip the sync before a tool call, for
  this test, fails it.

## Interfaces to other modules

- **From [Targets and measurement](01-targets-and-measurement.md).** The
  rules for taking a figure, controls, floors, and the reference machine.
  This module adds targets and changes none of that module's.
- **From [Verification](14-verification.md).** The rules every test
  follows, and the catalog, which gains the tests of modules 26 to 29.
- **To [The agent harness specifications](../agent-harness/03-conformance.md).**
  The kit is the evidence a conformance statement cites.
- **To the contracts lane's
  [conformance kit](../../plans/compiled-row-runtime/contracts-lane.md).**
  That kit is for clients of the engine. This one is for harnesses. They
  share the row server's fixtures and nothing else.

## Open questions

- **Durable figures on a developer's machine.** The targets through syncs
  are judged on the reference machine. Most runs of an agent happen on a
  person's own computer, where a sync that reaches stable media takes
  several times as long. Whether a harness on such a machine may group the
  syncs of several steps, and what a crash may then lose, is not decided.
- **A target for a step with several tool calls.** HTEST-2 states one tool
  call. A response with ten reads that run together has no figure.
- **Tokens.** The size of the requests a harness builds for a task is a
  cost a person pays. Whether a scenario states a bound on the bytes of the
  requests it expects, so that a change that grows every request fails a
  test, is open.
- **A target for replacing context.** A replacement costs a model request
  where the model service has no compaction of its own. No figure bounds
  how often one happens or what the harness adds to it.
- **Scenarios for the browsing provider.** They need a browser host. Which
  tier holds them, and whether the kit's browser host is a real browser, is
  for H.11 to state.
