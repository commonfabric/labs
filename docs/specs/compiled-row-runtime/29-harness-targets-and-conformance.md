# Harness targets and conformance

Module 29 of [the compiled row runtime](README.md). It states what
[the agent harness](26-agent-harness.md) is held to: how much time and
memory the harness itself may take, how a figure is taken, and the kit of
tests that decides whether an implementation conforms to
[the agent harness specifications](../agent-harness/README.md) and to
modules 26 to 28. Review it with knowledge of performance work and of
testing.

## Scope

In scope: the definition of harness time, the targets, their conditions,
controls and floors, the conformance kit, the scripted gateway, scenarios,
coverage of clauses, and the gate.

Out of scope: the targets of the engine
([Targets and measurement](01-targets-and-measurement.md)), the rules every
test follows ([Verification](14-verification.md#rules-every-test-follows),
which apply here unchanged), and the quality of a model's answers, which no
test here measures.

## Design

### Harness time

A model request takes seconds and a harness has no say in it. What a
harness controls is the time it adds: between a model's response and the
next request, around each tool call, and before the first request.

- **HTEST-1.** _Harness time_ is the elapsed time of a span, less the time
  the harness spent waiting on a model gateway, on a server of the engine,
  and on a process or service a provider called. The kit takes the waits
  outside the harness: the scripted gateway, the row server, and the kit's
  providers each record when a request arrived and when its response left
  ([TGT-5](01-targets-and-measurement.md#how-a-figure-is-taken)). The
  harness does not report its own time.

### Targets

The figures below are proposed before any control or floor has been taken
(HTEST-6, HTEST-7). They state what the design is expected to hold, and
package H.0 of
[the harness lane](../../plans/compiled-row-runtime/harness-lane.md) either
confirms each one or brings a changed figure to the owner before the loop
is written.

- **HTEST-2.** Each figure is harness time unless it says elapsed.

  | Operation | Median | p95 |
  | --- | --- | --- |
  | `describe`, from the start of the process to its exit, elapsed | 10 ms | 25 ms |
  | `run`, from the start of the process to the first model request leaving, with the profile on disk and no provider that connects anywhere | 10 ms | 25 ms |
  | The same with the Fabric provider, a session opened, and the target's tools described | 12 ms | 30 ms |
  | One step: a model's response of 4 KiB with one tool call, through the outcome of an in-process provider that returns 10 KiB, to the next request leaving, without the store's syncs | 0.5 ms | 2 ms |
  | The same step through its syncs | 4 ms | 10 ms |
  | A tool call's share of a step: the gate, the provider's return, the check of the label, handles, and the event, without syncs | 0.2 ms | 1 ms |
  | A sandbox call in a named session that is already running, beyond the floor for starting the same command | 1 ms | 4 ms |
  | A call of a verb through the Fabric provider | 0.3 ms | 1 ms |
  | Building a model request, for each MiB of its body | 2 ms | 5 ms |
  | An event, from durable to written to a client that follows | 0.2 ms | 1 ms |
  | Sending 10,000 stored events of 1 KiB to a client that follows from the start, elapsed | 100 ms | 250 ms |
  | `serve`, from the start of the process to accepting connections, with 1,000 stored sessions of which 10 had a turn in flight, elapsed | 50 ms | 150 ms |
  | One step through its syncs, while 100 sessions each run a turn | 8 ms | 20 ms |

- **HTEST-3.** Memory, as the resident set of the process:

  | State | Limit |
  | --- | --- |
  | `describe` at its exit | 10 MiB |
  | `serve` with no session | 20 MiB |
  | Each open session with no turn running, added to the above | 64 KiB |
  | Each running turn, added to the above | 4 MiB and twice the size of its largest model request |

  A session with no turn running holds none of its transcript in memory.
- **HTEST-4.** Counts of work, each fixed by the design and none growing
  with the length of a run:

  | Count | Value |
  | --- | --- |
  | Syncs of the store for one step | Two: the response, and the step's outcomes (AGENT-46) |
  | Bytes the store writes for one step | The size of the step's events, within a tenth (AGENT-45) |
  | Times a model request's body is built | Once for each request sent |
  | Events read from the store to start a turn of a stored session | The session's events, once |
  | Rows the store reads to send one new event to a client that follows | One |

  Each target of HTEST-2 other than the request's body, and each count,
  holds unchanged as a run grows from 10 steps to 2,000 and as the store
  grows from 10 sessions to 10,000.

### How a figure is taken

- **HTEST-5.** The rules of
  [How a figure is taken](01-targets-and-measurement.md#how-a-figure-is-taken)
  apply: a figure names its endpoint (TGT-2), delay is injected on a socket
  between processes (TGT-4), counts are taken outside the code under test
  (TGT-5), and a 95th percentile is taken from at least 300 samples (TGT-6).
  In addition:

  - The binary is a release build, started as a deployment starts it.
  - The gateway is the kit's scripted gateway in another process, which
    returns each response with no delay of its own.
  - The engine's server is a real server in another process on the same
    machine, with CFC enforced.
  - The run's mode is `enforce-explicit`, and its store is a file whose
    sync reaches stable media.
  - The machine is the reference machine the implementation plan names. A
    figure from another machine is reported as taken on other hardware.

- **HTEST-6.** A control is today's harness, at one commit, in the same
  scenario and against the same scripted gateway, for each operation it has
  a counterpart for ([TGT-40](01-targets-and-measurement.md#controls)). The
  record lists the operations it has no counterpart for. Two controls exist
  already (G-081): starting the program and printing its capabilities takes
  0.44 s at the median of four runs after the first and 190 to 196 MiB, and
  1.25 s and 440 MiB on the first run.
- **HTEST-7.** A floor is the same operation written by hand in Rust with
  no harness ([TGT-18](01-targets-and-measurement.md#floors)): a process
  that starts and exits, one appended row with one sync, a JSON document of
  a stated size encoded once, a command started under `runsc` in a running
  container, and one request and response on a local socket. Every figure
  is printed beside its floor, and one more than five times its floor is
  investigated before anything is built on it (TGT-19, TGT-20).

### The conformance kit

Of the 296 test files of today's harness, 12 start a process (G-091). The
others reach into the implementation and say nothing about another one. The
kit is the set of tests that does.

- **HTEST-8.** The kit drives a harness binary through its commands and the
  host protocol, and through nothing else. It observes four things: the
  bytes of every request the scripted gateway received, the calls its own
  providers and endpoints received, the rows of the engine's server, and
  the export. It links the records crate and no other crate of the
  harness.
- **HTEST-9.** The _scripted gateway_ is a server that speaks each wire
  format of AGENT-21. A scenario states the response to each request in
  turn, and a response may take values from earlier requests, such as a
  handle the harness minted. The gateway records every request whole. A
  request the scenario did not expect fails the scenario.
- **HTEST-10.** A _scenario_ is a file: a profile, the fixtures of the row
  server and of the sandbox, the prompt parts with their roles, the script
  of the gateway, faults to inject, and expectations. An expectation is
  about what the model was shown, an event, a row, a file of the export, or
  the processes left running.
- **HTEST-11.** Every clause of the agent harness specifications and every
  requirement of modules 26 to 28 names at least one scenario, or states
  which unit test or which reading of the source checks it. A script reads
  the clauses, the requirements, and the scenarios, and fails when one has
  neither.
- **HTEST-12.** Every claim about what a model is not shown is tested in
  two worlds that differ only in the value that is to stay hidden. The
  requests the scripted gateway received are compared byte for byte, as
  [the paired-worlds test](14-verification.md#the-six-tests) compares
  observations.
- **HTEST-13.** The audit (RUN-19) runs on the export of every scenario and
  passes, or reports the defect the scenario injected.
- **HTEST-14.** Scenarios are in three tiers. The first needs no sandbox
  and runs for every pull request, on Linux and on macOS. The second needs
  a real `runsc` and runs where one is installed. The third checks each
  gateway adapter against recorded traffic of its provider. No tier calls a
  model.
- **HTEST-15.** For every scenario of the first tier, the kit kills the
  harness at each event's boundary in turn, restarts it, and resumes. The
  final rows, the calls each provider received, and the export are those of
  the run that was not interrupted, apart from the outcomes AGENT-47 marks
  as interrupted.
- **HTEST-16.** The first scenarios are taken from the tests of today's
  harness, one for each behavior this design keeps. Before the loop is
  written they run against today's harness through an adapter, and the
  requests the gateway received are kept as the expected bytes. A scenario
  whose expected bytes change by design names the requirement that changes
  them.
- **HTEST-17.** The conformance statement that
  [the conformance document](../agent-harness/03-conformance.md) requires is
  written from the kit's result: the classes claimed, the scenarios behind
  each clause, and each deviation with its owner.

### Coverage of the contract

The agent harness specifications hold 83 clauses in 13 areas. The table
says which tests of modules 26 to 28 cover each area. HTEST-11 holds the
map clause by clause.

| Area | Clauses | Covered by |
| --- | --- | --- |
| Invocation, `AH-INV` | 5 | T-AGENT-3, T-AGENT-4, T-RUN-13 |
| Capabilities, `AH-CAP` | 4 | T-RUN-8, T-RUN-14, T-TOOL-10 |
| Lifecycle, `AH-LIFE` | 7 | T-AGENT-12, T-AGENT-15, T-AGENT-16, T-RUN-13 |
| Tools, `AH-TOOL` | 10 | T-AGENT-1, T-AGENT-7, T-TOOL-2, T-TOOL-13 |
| Containment, `AH-CONT` | 6 | T-TOOL-7, T-TOOL-8, T-TOOL-12, T-TOOL-15 |
| Delegation, `AH-DEL` | 5 | T-AGENT-10, T-AGENT-11 |
| Interactive sessions, `AH-INT` | 5 | T-RUN-2 to T-RUN-5 |
| References, `AH-REF` | 4 | T-AGENT-8 |
| Observations, `AH-OBS` | 2 | T-TOOL-8, T-HTEST-5 |
| Artifacts, `AH-ART` | 5 | T-AGENT-12, T-RUN-5, T-RUN-8 |
| Usage, `AH-USAGE` | 6 | T-AGENT-11, T-HTEST-6 |
| Diagnostics, `AH-DIAG` | 4 | T-AGENT-14, T-RUN-13 |
| CFC, `AH-CFC` | 20 | T-AGENT-4 to T-AGENT-7, T-AGENT-10, T-TOOL-3, T-TOOL-7, T-RUN-6 |

### The gate

- **HTEST-18.** The harness replaces today's at the cutover only if all of
  these hold, and a person decides:

  - Every scenario of the three tiers passes, and HTEST-11's script finds
    no clause without a check.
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
| A figure is compared with one from a different endpoint or a different machine | HTEST-5, HTEST-6 | T-HTEST-1 | G-081 |
| A cost that grows with the length of a run is not seen because every test is short | HTEST-4 | T-HTEST-3 | G-082 |
| One process holds every transcript of every job in memory | HTEST-3 | T-HTEST-4 | G-083 |
| A second implementation cannot be checked because the tests import the first | HTEST-8 | T-HTEST-2 | G-091 |
| A clause of the contract has no test, and nobody knows | HTEST-11 | T-HTEST-2 | G-092 |
| A leak to a model is missed because the test read the harness's own account of what it sent | HTEST-8, HTEST-12 | T-HTEST-2 | G-053 |
| The rewrite changes a behavior nobody meant to change | HTEST-16 | T-HTEST-7 | G-091 |
| A test passes against a model's live answer one day and fails the next | HTEST-14 | T-HTEST-6 | G-091 |

## Tests

These are tests of the kit and of the targets. The tests of the harness's
behavior are in modules 26 to 28.

- **T-HTEST-1. The clock.** A scenario whose scripted gateway and provider
  each delay by a fixed time reports the same harness time as the same
  scenario with no delay, within the spread of the measurement. A harness
  built to sleep for 5 ms in a step, for this test, is reported 5 ms
  slower.
- **T-HTEST-2. The kit catches a broken harness.** For each of a list of
  defects built into a harness for this test, at least one scenario fails:
  a label check skipped, a handle minted from text, an event sent twice, a
  withheld value included in a request, an event lost on reconnect, a
  process left after a cancel
  ([VERIFY-17](14-verification.md#rules-every-test-follows)). The coverage
  script fails when a clause is removed from a scenario's list.
- **T-HTEST-3. Growth.** The targets and counts of HTEST-2 and HTEST-4 are
  taken at 10, 200, and 2,000 steps of one run and at 10, 1,000, and 10,000
  stored sessions, and each holds at every size.
- **T-HTEST-4. Memory.** The resident set is taken at each state of
  HTEST-3, with 1,000 open sessions and with 100 turns running, and is
  within the limits.
- **T-HTEST-5. An attachment does not change.** A scenario attaches a file
  to a model's context, then replaces the file in the sandbox, then
  resumes. Every later request carries the bytes first attached.
- **T-HTEST-6. Adapters against recordings.** Each adapter, given the
  recorded traffic of its provider, yields the recorded messages and the
  recorded usage. A counter absent from a recording is absent from the
  result. Usage with children and without is distinguished in a run with
  two children.
- **T-HTEST-7. The first scenarios.** Each scenario taken from today's
  tests passes against today's harness before any code of the new one
  exists, and the record states which scenarios changed their expected
  bytes and under which requirement.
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
- **Scenarios for the browsing provider.** They need a browser host. Which
  tier holds them, and whether the kit's browser host is a real browser, is
  for H.11 to state.
