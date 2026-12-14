# The harness lane

Part of [the implementation plan](README.md). It builds the agent harness
in Rust, as a client of the engine, in the layers the specification names,
and it replaces `runtime/cf-harness` and `runtime/agent-runner` at the
cutover. It also builds the kit that decides whether a harness conforms,
before the harness.

Specification:
[The agent harness](../../specs/compiled-row-runtime/26-agent-harness.md),
[Tool providers](../../specs/compiled-row-runtime/27-tool-providers.md),
[Harness runs and records](../../specs/compiled-row-runtime/28-harness-runs-and-records.md),
[Harness targets and conformance](../../specs/compiled-row-runtime/29-harness-targets-and-conformance.md),
and [the agent harness specifications](../../specs/agent-harness/README.md),
which stay the authority on behavior. What today's harness does is recorded
in
[ledger G](../../history/development/2026-12-14-agent-harness-inventory/ledger-g-agent-harness.md).

## Why this is a lane and not a package of the contracts lane

[C.16](contracts-lane.md) moves today's harness onto the engine by an
adapter. That keeps a TypeScript program of 95,000 lines whose loop knows
each tool by name, whose label arithmetic is the replaced runner's, and
which needs Deno wherever an agent runs (G-001, G-002, G-052). The owner
asked on 2026-12-14 for the harness in Rust, with the deployment and CFS
changing at the cutover and nothing kept compatible across it.

Most of this lane needs no engine. The records, the kit, the loop, the
gateway, the store, the host protocol, the sandbox provider, and the web
provider depend on nothing the core lane builds, so they start when the
Cargo workspace exists. Only the Fabric provider, the knowledge provider,
and the worker wait on the engine.

Two things are built before any code of the harness: the controls and
floors (H.0), so that the targets are fixed against measurements, and the
kit with its first scenarios passing against today's harness (H.2), so
that the behavior being kept is written down by a test and not by memory.

## Work packages

| Package | Needs | Owns |
| --- | --- | --- |
| H.0 Controls and floors | Today's harness, M0's reference machine | The measurement scripts and their record |
| H.1 Records | M1's workspace | `harness-records` and the committed schemas |
| H.2 The kit and the first scenarios | H.1 | The kit, the scripted gateway, the scenarios, an adapter for today's harness |
| H.3 The store and the loop | H.1, H.2 | `harness-store`, `harness-loop` |
| H.4 The model gateway | H.1 | `harness-model` |
| H.5 Commands and the host protocol | H.3, H.4 | `cf-harness`, profiles |
| H.6 The sandbox provider | H.3 | `harness-sandbox` |
| H.7 The Fabric provider | H.3, and C.2, C.6, C.7, C.9 of the contracts lane | `harness-fabric` |
| H.8 Labels end to end, and the audit | H.6, H.7 | The paired-worlds scenarios, the audit, the correspondence gate's paths |
| H.9 The web and skills providers | H.6 | `harness-web`, `harness-skills` |
| H.10 The knowledge provider | H.7, M7 | `harness-knowledge` |
| H.11 The browsing provider | H.8 | `harness-browsing`, the kit's browser host |
| H.12 Host tools | H.5 | `harness-host-tools`, a reference endpoint, the kit for CFS |
| H.13 The worker | H.7, M9 | The worker in `cf-harness`, the request pattern's fixture |
| H.14 The console | H.5 | `runtime/harness-console/` |
| H.15 Targets, the statement, and removal | Every package above, M12 | The figures, the conformance statement, the removal |

H.1, H.4, and H.0 start together. H.3 starts when H.2's first scenarios
pass against today's harness. H.6, H.9, H.12, and H.14 own different files
and run at the same time, as do H.7 and H.4. Two packages never write the
same file.

The crates are members of the core's Cargo workspace, under
`runtime/core/harness/`, one directory for each crate.

### H.0 Controls and floors

- [ ] **Goal.** A control for each operation of HTEST-2 that today's
      harness has a counterpart for, a floor for each, and a recommendation
      on every proposed figure: kept, or changed with the reason.
- **Read first.** Harness targets and conformance: "Targets", "How a figure
  is taken". Targets and measurement: "Controls", "Floors". Ledger G:
  G-081 to G-084.
- **Files owned.** `runtime/core/harness/floors/`, a scripted gateway
  sufficient for controls, and the record under
  `docs/history/development/performance/`.
- **Rules.** Today's harness is driven through its chat service on standard
  input and output, with its gateway address set to the scripted gateway.
  Nothing in `runtime/cf-harness` is changed to make it measurable. An
  operation with no counterpart is listed as having none.
- **Done when.** The record holds a control or "no counterpart", and a
  floor, for every row of HTEST-2 and HTEST-3, and the owner has ruled on
  each changed figure.

### H.1 Records

- [ ] **Goal.** Every record of a run, every message of the host protocol,
      and every body of the host tools protocol is a Rust type with a
      committed JSON Schema (RUN-17).
- **Read first.** Harness runs and records: "The host protocol", "Records".
  Tool providers: "What a provider is", "Host tools". The agent harness
  specifications, for what AH-ART-1 and AH-CFC-16 require a run to keep.
- **Files owned.** `runtime/core/harness/records/`.
- **Rules.** No type is named for a product. A label is the kernel's
  serialized form. The crate holds no behavior beyond encoding and
  decoding.
- **Tests.** T-RUN-8, for the part that needs no harness.
- **Done when.** The schemas are committed, the test that compares
  generated and committed schemas runs in continuous integration, and a
  reader generated from them in Python decodes each example.

### H.2 The kit and the first scenarios

- [ ] **Goal.** The conformance kit of HTEST-8 to HTEST-16, with the
      scripted gateway, the coverage script, and scenarios taken from
      today's tests, each passing against today's harness through an
      adapter.
- **Read first.** Harness targets and conformance: "The conformance kit",
  "Coverage of the contract". Verification: "Rules every test follows".
  Ledger G: G-091.
- **Files owned.** `runtime/core/harness/kit/`, with its scenarios and the
  adapter that presents today's harness to the kit.
- **Rules.** A scenario states what a model is shown as bytes of a request.
  The adapter lives in the kit and is deleted at H.15. A behavior of
  today's harness that this design changes gets a scenario that is marked
  as expected to fail against today's harness, with the requirement that
  changes it. The tests of `test/prompt-loop.test.ts`,
  `test/tools-execution.test.ts`, `test/interactive-chat-service.test.ts`,
  `test/sandbox-runtime-default.test.ts`, and `test/cfc-properties/` are
  read first, because they hold most of the behavior.
- **Tests.** T-HTEST-1, T-HTEST-2, T-HTEST-7.
- **Done when.** Every clause of the agent harness specifications names a
  scenario or a stated other check, the coverage script runs in continuous
  integration, and the first tier passes against today's harness apart
  from the scenarios marked as changed.

### H.3 The store and the loop

- [ ] **Goal.** A run, a turn, mediation, handles, child runs, and the
      event log, with the provider and gateway traits, passing the kit's
      scenarios that need only a provider written in a test.
- **Read first.** The agent harness: all of "Design". Tool providers:
  "What a provider is".
- **Files owned.** `runtime/core/harness/store/`,
  `runtime/core/harness/loop/`.
- **Rules.** The loop crate's manifest lists the records crate, the store
  crate, and the kernel (AGENT-2). A label operation is a call of the
  kernel (AGENT-3). The loop holds no text for a named tool.
- **Tests.** T-AGENT-1, T-AGENT-2, T-AGENT-4 to T-AGENT-15.
- **Done when.** Those tests pass with the kit's own provider, T-AGENT-13
  holds at 2,000 turns, and one behavior broken on purpose is seen to fail
  a scenario.

### H.4 The model gateway

- [ ] **Goal.** The adapters of AGENT-21, with retry, usage, attribution,
      and the credential flows today's harness has.
- **Read first.** The agent harness: "The model gateway". The agent harness
  specifications: sections 2 and 11.
  `runtime/cf-harness/docs/OPENAI_CODEX_PROTOCOL.md`.
- **Files owned.** `runtime/core/harness/model/`.
- **Rules.** No request is sent to a live provider in a test. An adapter
  and a wire format are chosen by configuration.
- **Tests.** T-AGENT-3, T-AGENT-14, T-HTEST-6.
- **Done when.** Each adapter reproduces its recorded traffic, and a run
  with no model configured is refused.

### H.5 Commands and the host protocol

- [ ] **Goal.** The binary with `describe`, `run`, `serve`, `export`, and
      the commands of the harness's home, sessions, the protocol on a
      socket and on standard input and output, and profiles.
- **Read first.** Harness runs and records: "Commands" to "Profiles",
  "Records", "Diagnostics".
- **Files owned.** `runtime/core/harness/cf-harness/`.
- **Rules.** `run` goes through the code `serve` runs (RUN-1). The settings
  for the key, the delegations, the deployment, and the target keep the
  names [the launch path](launch-path.md#the-agent-harness) gives them.
- **Tests.** T-RUN-1 to T-RUN-5, T-RUN-7, T-RUN-8, T-RUN-11, T-RUN-13.
- **Done when.** The kit drives the binary and no longer the loop crate
  directly.

### H.6 The sandbox provider

- [ ] **Goal.** The shell and file tools under `runsc`, on Linux and on
      macOS, with what a process read returned as a label.
- **Read first.** Tool providers: "The sandbox provider". The agent harness
  specifications: section 6. `runtime/cf-harness/README.md`, "The sandbox's
  network" and "Sandbox runtimes". Ledger G: G-026.
- **Files owned.** `runtime/core/harness/sandbox/`.
- **Rules.** The flags, the bundle, and the two file descriptors are those
  today's driver uses, so the `runsc` fork and its policy do not change.
  The provider imports nothing of the engine but the kernel.
- **Tests.** T-TOOL-7, T-AGENT-15 for a sandbox call, and the scenarios of
  the second tier.
- **Done when.** The second tier passes on Linux in continuous integration
  and on macOS on the reference machine.

### H.7 The Fabric provider

- [ ] **Goal.** A run reaches the engine as TOOL-13 to TOOL-20 say. This
      package takes over the goal of C.16, and the adapter in
      `runtime/cf-harness/src/row-adapter/` is its reference for what the
      protocol needs (G-046).
- **Read first.** Tool providers: "The Fabric provider". Surfaces: "The
  agent harness". Identity and delegation: "Acting for a principal".
  Invocation and outcomes: "What the sender is shown", "Finding an outcome
  again".
- **Files owned.** `runtime/core/harness/fabric/`.
- **Rules.** The provider compiles nothing (AGENT-4). The open question on
  the client library's dependencies is settled with the contracts lane
  before this package starts. The two rows of "Rulings needed" in the agent
  harness module are built as proposed and marked.
- **Tests.** T-TOOL-4 to T-TOOL-6, T-AGENT-10, and the harness cases of
  T-IDENT-4, T-IDENT-5, and T-CALL-4.
- **Done when.** A run with a delegation places an order in the fixture
  bakery, and a run whose delegation is revoked fails with `authority`.

### H.8 Labels end to end, and the audit

- [ ] **Goal.** Every claim about what a model is not shown holds in two
      worlds, through the sandbox and the Fabric provider together, and
      the audit reads an export.
- **Read first.** The agent harness: "The ceiling and the conversation's
  label", "Rulings needed". The agent harness specifications: the CFC
  integration profile and its correspondence document.
  [The correspondence procedure](../../development/cfc-spec-correspondence.md).
  Ledger G: G-051 to G-059.
- **Files owned.** The paired-worlds scenarios of the kit,
  `runtime/core/harness/audit/`, and the list of paths in
  `tasks/check-cfc-correspondence.ts` and in the repository's `AGENTS.md`
  that name the harness's label code (G-093).
- **Rules.** Each of G-053 to G-058 gets a scenario that fails against
  today's harness and passes against this one.
- **Tests.** T-AGENT-5, T-AGENT-6, T-TOOL-3, T-RUN-6, T-RUN-9.
- **Done when.** The correspondence gate names the Rust paths, and the
  audit passes on every export of the kit.

### H.9 The web and skills providers

- [ ] **Goal.** Fetch as TOOL-27 to TOOL-29 say, and skills as TOOL-30 to
      TOOL-32 say.
- **Read first.** Tool providers: "The web provider", "The skills
  provider". `runtime/cf-harness/docs/SKILLS_SUPPORT_SPEC.md`. Ledger G:
  G-027.
- **Files owned.** `runtime/core/harness/web/`,
  `runtime/core/harness/skills/`.
- **Tests.** T-TOOL-8, T-TOOL-12, T-HTEST-5.

### H.10 The knowledge provider

- [ ] **Goal.** Search of the documentation and of the pattern index, with
      research as a child profile.
- **Read first.** Tool providers: "The knowledge provider". Ledger G:
  G-024, G-025.
- **Needs.** M7, for the compiler crate that checks an example, and the
  pattern index's own move to this engine.
- **Files owned.** `runtime/core/harness/knowledge/`.
- **Tests.** T-AGENT-11, and a scenario that publishes a pattern through a
  save.

### H.11 The browsing provider

- [ ] **Goal.** Browsing tasks as TOOL-35 to TOOL-38 say, with the roles as
      child profiles.
- **Read first.** Tool providers: "The browsing provider".
  `runtime/cf-harness/README.md`, "A browser host" and "Browser sessions".
- **Files owned.** `runtime/core/harness/browsing/`, and the kit's browser
  host.
- **Rules.** This package states which tier holds its scenarios.
- **Tests.** T-TOOL-11.

### H.12 Host tools

- [ ] **Goal.** The protocol of TOOL-39 to TOOL-46, a reference endpoint,
      and what CFS needs to move its tools: the schemas, the endpoint as an
      example, and scenarios CFS can run against its own endpoint.
- **Read first.** Tool providers: "Host tools". Ledger G: G-021 to G-023.
- **Files owned.** `runtime/core/harness/host-tools/`, and the reference
  endpoint in the kit.
- **Tests.** T-TOOL-9, T-TOOL-10, T-TOOL-13.
- **Done when.** The reference endpoint serves a tool that waits on a
  person, and a harness run uses it with no name of a product in any
  message.

### H.13 The worker

- [ ] **Goal.** A request from a pattern becomes a session and a result row
      (RUN-15).
- **Read first.** Harness runs and records: "The worker". Effects and
  agents: "The agent harness".
- **Files owned.** The worker in `runtime/core/harness/cf-harness/`, and a
  fixture pattern that holds requests.
- **Tests.** T-RUN-12.

### H.14 The console

- [ ] **Goal.** The console's pages as a client of the host protocol
      (RUN-22).
- **Read first.** Harness runs and records: "The console".
  `runtime/cf-harness/console/README.md`. Ledger G: G-062.
- **Files owned.** `runtime/harness-console/`.
- **Rules.** The pages' types are generated from the committed schemas.
  Deno bundles the pages when they are built and is not needed to serve
  them.
- **Tests.** T-RUN-10.

### H.15 Targets, the statement, and removal

- [ ] **Goal.** The figures of HTEST-2 to HTEST-4, the conformance
      statement, and the removal of what is replaced.
- **Read first.** Harness targets and conformance: "The gate".
  [M12](m12-cutover.md).
- **Files owned.** The record of figures, the conformance statement, and at
  the cutover the removal of `runtime/cf-harness`, `runtime/agent-runner`,
  the harness's export of `runtime/pattern-index`, the runner's record of
  an agent run, and the kit's adapter for today's harness.
- **Tests.** T-HTEST-3, T-HTEST-4, T-HTEST-8.
- **Done when.** The gate of HTEST-18 holds and a person has decided.

## What CFS changes

CFS changes at the cutover, and this lane gives it what to change against.
None of this is work in this repository.

| Today (ledger G, G-064) | After |
| --- | --- |
| Starts `deno run` on six entry points, with labs vendored as a workspace | Starts the `cf-harness` binary of a release |
| The Loom host, the batch adapter, the chat service on standard input and output, the jobs socket | The host protocol, on a socket or on standard input and output |
| Hand copies of the chat protocol's constants, the manifest's builder, the job fields, and two readers of a run's files | Readers and writers generated from the committed schemas, and `export` |
| The Loom run manifest | The caller's record (RUN-11) |
| Eleven Loom tools and the Weaver's actions, compiled into labs | Tools of a host tools endpoint that CFS serves |
| The command endpoint with a run identifier as its only header | The same endpoint, on the protocol of TOOL-40, with a secret |
| The browser stream relayed through the jobs socket | A browser host address in the profile |
| `profiles.json` in the agent runner's schema | Profiles in the schema of RUN-13 |
| A second derivation of which sandbox runtime is chosen | `describe` |

## The gate

**Gate H.** The conditions of
[HTEST-18](../../specs/compiled-row-runtime/29-harness-targets-and-conformance.md#the-gate)
hold, the result is recorded, and a person decides. [M12](m12-cutover.md)
does not remove today's harness before that.

## Changes this asks of the specification and the plan

This lane's pull request adds modules 26 to 29 to the specification's
module table and to its catalog of tests, adds D43 as proposed, names
ledger G beside the other ledgers, and lists this lane in the plan. It makes
no other change. These remain to be made:

- **The decision register.** Give D43 a row, with what it replaces.

- **D35.** Its last sentence keeps the agent harness on the TypeScript row
  client. With D43 ruled, the sentence names the mount and the shell
  alone.
- **[The launch path](launch-path.md), "Deno when the harness runs".** It
  records the ruling of 2026-12-13 that the harness stays a Deno program.
  With D43 ruled, it records that ruling as replaced, and its commands
  start the binary. The settings it names are kept (RUN-21).
- **The specification's table of what is replaced and kept.** The row for
  `runtime/cf-harness` says "Kept as a surface". It becomes "Replaced by a
  Rust program", with modules 26 to 29.
- **Module 24, "The agent harness".** Add the rows that host tools serve
  for CFS and the Weavers, and point the existing rows at TOOL-13 to
  TOOL-20.
- **Module 10, EFFECT-49.** Point "as its specification states" at AGENT-26
  to AGENT-34.
- **Module 08, "Rulings needed".** Add the two rows of the agent harness
  module.
- **C.16.** Replace its goal with a pointer to H.7, or keep it as the
  adapter that H.7 reads and M12 deletes.
- **M9.6.** "The harness's adapter" becomes the Fabric provider of H.7 and
  the worker of H.13.
- **M12.** Add the removals of H.15 to the list of what the cutover
  removes.
- **The agent harness specifications.** The first implementation profile
  and the paths the conformance document cites move to the new harness at
  the cutover. AH-CFC-1 names "the runner" as the owner of labels, and that
  becomes the engine's server.
