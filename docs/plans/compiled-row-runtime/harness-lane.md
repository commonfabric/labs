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

Most of this lane needs little of the engine. The records, the kit, the
loop, the gateway, the store, the control protocol, the sandbox provider,
and the web provider need the Cargo workspace (M0.4), the kernel crate
(M1.7), and the kernel's row of H.16, and nothing else the core lane
builds. The Fabric provider, the
knowledge provider, and the worker wait on the engine.

Two things are built before any code of the harness. The controls and
floors (H.0) fix the targets against measurements. The kit, with the
scenarios for behavior that is kept passing against today's harness (H.2),
states that behavior as tests before the code that has to keep it exists.

## Work packages

| Package | Needs | Owns |
| --- | --- | --- |
| H.0 Controls and floors | Today's harness, the plan's reference machine | The measurement scripts and their record |
| H.1 Records | M0.4 | `harness-records` and the committed schemas |
| H.2 The kit and the scenarios for behavior that is kept | H.1 | The kit, the scripted gateway, the kit's tool endpoint, the scenarios, an adapter for today's harness |
| H.3 The store and the loop | H.1, M1.7, and the kernel's row of H.16 | `harness-store`, `harness-loop` |
| H.4 The model gateway | H.1, and the gateway's trait, which is the first thing H.3 merges | `harness-model` |
| H.5 Commands, the control protocol, and external tools | H.2, H.3, H.4 | `cf-harness`, `harness-external-tools`, profiles |
| H.6 The sandbox provider | H.5 | `harness-sandbox` |
| H.7 The Fabric provider | H.5, C.2, C.6, C.7, and C.9 of the contracts lane, and seven rows of H.16 | `harness-fabric` |
| H.8 Labels end to end, and the audit | H.6, H.7 | The paired-worlds scenarios, the audit, the correspondence gate's paths |
| H.9 The web and skills providers | H.6, and the kernel's row of H.16 | `harness-web`, `harness-skills` |
| H.10 The knowledge provider | H.7, and the kit's stand-in for the pattern index (H.2) | `harness-knowledge` |
| H.11 The browsing provider | H.8 | `harness-browsing`, the kit's browser host |
| H.12 What CFS builds against | H.5 | `reference-endpoint`, the schemas' release, the scenarios CFS runs |
| H.13 The worker | H.7, M9, and the sink's row of H.16 | The worker's module in `cf-harness`, the request pattern's fixture |
| H.14 The console | H.5 | `runtime/harness-console/` |
| H.15 Targets, the statement, and removal | Every package above | The figures, the conformance statement, the list of what M12.5 removes |
| H.16 What the engine adds | The lanes that own the modules named | Nine changes to the engine's specification and crates |

H.0, H.1, and H.16 start together. H.3 starts when H.2's scenarios for
behavior that is kept pass against today's harness. H.6, H.12, and H.14
own different files and run at the same time, and so do H.7 and H.9. Two
packages never write the same file.

The crates are members of the core's Cargo workspace, under
`runtime/core/harness/`, one directory for each crate.

Every test of modules 26 to 29 is named by one package below. Where a test
has parts that need different providers, each package names its part.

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

- [ ] **Goal.** Every record of a run, every message of the control
      protocol, and every body of the external tools protocol is a Rust
      type with a committed JSON Schema (RUN-17).
- **Read first.** Harness runs and records: "The control protocol",
  "Records". Tool providers: "What a provider is", "External tools". The
  agent harness specifications, for what AH-ART-1 and AH-CFC-16 require a
  run to keep.
- **Files owned.** `runtime/core/harness/records/`.
- **Rules.** No type is named for a product. A label is the kernel's
  serialized form. The crate holds no behavior beyond encoding and
  decoding. A recorded terminal state is written `cancelled`, as the
  contract and today's records write it.
- **Tests.** The part of T-RUN-8 that compares generated and committed
  schemas.
- **Done when.** The schemas are committed, that test runs in continuous
  integration, and a reader generated from them in Python decodes each
  example.

### H.2 The kit and the scenarios for behavior that is kept

- [ ] **Goal.** The conformance kit of HTEST-8 to HTEST-12 and HTEST-14 to
      HTEST-16, with the scripted gateway, the kit's tool endpoint, the
      coverage script, and a scenario for each behavior of today's harness
      that this design keeps, each passing against today's harness through
      an adapter.
- **Read first.** Harness targets and conformance: "The conformance kit",
  "Coverage of the contract". Verification: "Rules every test follows".
  Ledger G: G-091.
- **Files owned.** `runtime/core/harness/kit/`, with its scenarios and the
  adapter that presents today's harness to the kit.
- **Rules.** A scenario states what a model is shown as a request in the
  model service's format. The adapter is part of the kit and is deleted at
  H.15. The table of HTEST-16 lists each tool name that changes, such as
  `finish_task` to `finish`. A behavior of today's harness that this
  design changes gets a scenario that is not marked as kept, with the
  requirement that changes it. The tests of `test/prompt-loop.test.ts`,
  `test/tools-execution.test.ts`,
  `test/interactive-chat-service.test.ts`,
  `test/sandbox-runtime-default.test.ts`, and `test/cfc-properties/` are
  read first, because they hold most of the behavior.
- **Tests.** T-HTEST-7.
- **Done when.** Every clause of the agent harness specifications is
  listed by a scenario or has a stated other check, the coverage script
  runs in continuous integration, and the scenarios marked as kept pass
  against today's harness.

### H.3 The store and the loop

- [ ] **Goal.** A session, a turn, a run, mediation, handles, child runs,
      replacing context, and the event log, with the traits a provider and
      a gateway implement.
- **Read first.** The agent harness: all of "Design". Tool providers:
  "What a provider is".
- **Files owned.** `runtime/core/harness/store/`,
  `runtime/core/harness/loop/`.
- **Rules.** The gateway's trait and the provider's trait are merged
  first, so that H.4 can start. The loop crate's manifest lists the
  records crate, the store crate, and the kernel (AGENT-2). A label
  operation is a call
  of the kernel (AGENT-3). The loop holds no text for a named tool. The
  crates are tested here by unit tests with a provider and a gateway
  written in the tests. The kit's scenarios run from H.5, when a binary
  exists.
- **Tests.** The readings of the source in T-AGENT-1 and T-AGENT-2, and
  the unit tests of the two crates.
- **Done when.** Unit tests cover every requirement of "A turn",
  "Handles", "Child runs", and "Durability", and the store's bytes for a
  step are the same at the 100th and the 2,000th step.

### H.4 The model gateway

- [ ] **Goal.** The adapters of AGENT-21, with retry, usage, attribution,
      and the credential flows today's harness has.
- **Read first.** The agent harness: "The model gateway". The agent harness
  specifications: sections 2 and 11.
  `runtime/cf-harness/docs/OPENAI_CODEX_PROTOCOL.md`.
- **Files owned.** `runtime/core/harness/model/`.
- **Rules.** No request is sent to a model service in a test. An adapter
  and a wire format are chosen by configuration.
- **Tests.** T-HTEST-6.
- **Done when.** Each adapter reproduces its recorded traffic.

### H.5 Commands, the control protocol, and external tools

- [ ] **Goal.** The binary with `describe`, `run`, `serve`, `export`, and
      the commands of the harness's home; sessions; the protocol on a
      socket and on standard input and output; profiles; and the provider
      for external tools. From this package on, the kit drives the binary.
- **Read first.** Harness runs and records: "Commands" to "Profiles",
  "Records", "Diagnostics". Tool providers: "External tools".
- **Files owned.** `runtime/core/harness/cf-harness/`,
  `runtime/core/harness/external-tools/`.
- **Rules.** `run` goes through the code `serve` runs (RUN-1). The settings
  for the key, the delegations, the deployment, and the target keep the
  names [the launch path](launch-path.md#the-agent-harness) gives them.
  The harnesses with a defect built in, which T-HTEST-2 and T-HTEST-8
  need, are builds of this binary with a feature of the build that is off
  in every release.
- **Tests.** The parts of T-AGENT-1 and T-AGENT-2 that run through the
  kit, T-AGENT-3 to T-AGENT-14, the part
  of T-AGENT-15 that needs no sandbox, T-AGENT-16 to T-AGENT-20, T-TOOL-1
  to T-TOOL-3, T-TOOL-9, T-TOOL-10, T-TOOL-13, the first two paths of
  T-RUN-1, T-RUN-2 to T-RUN-5, T-RUN-7, T-RUN-8, T-RUN-11, T-RUN-13 to
  T-RUN-15, T-HTEST-1, T-HTEST-2, and T-HTEST-8.
- **Done when.** Those tests pass through the kit, and one behavior broken
  on purpose is seen to fail a scenario.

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
- **Tests.** T-TOOL-7, T-TOOL-15, T-HTEST-5, and the sandbox part of
  T-AGENT-15.
- **Done when.** The second tier passes on Linux in continuous integration
  and on macOS on a developer's machine.

### H.7 The Fabric provider

- [ ] **Goal.** A session reaches the engine as TOOL-13 to TOOL-20 say.
      This package takes over the goal of C.16, and the adapter in
      `runtime/cf-harness/src/row-adapter/` is its reference for what the
      protocol needs (G-046).
- **Read first.** Tool providers: "The Fabric provider". The agent harness:
  "What this asks of the engine". Surfaces: "The agent harness". Identity
  and delegation: "Acting for a principal". Invocation and outcomes: "What
  the sender is shown", "Finding an outcome again".
- **Files owned.** `runtime/core/harness/fabric/`.
- **Rules.** The provider compiles nothing (AGENT-4), so it starts after
  the client library's row of H.16. The rows of "Rulings needed" in the
  agent harness module are built as proposed and marked. Where the server
  sends no label with a result, the provider uses the engine session's
  bound on reads (TOOL-18), and that fallback is removed when H.16's row
  on labels is built.
- **Tests.** T-TOOL-4 to T-TOOL-6, T-TOOL-14, T-TOOL-16.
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
- **Tests.** The cases of T-AGENT-5 and T-AGENT-6 that pass a value
  between the sandbox and a space, T-RUN-6, T-RUN-9, and HTEST-13 over
  every scenario.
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
- **Tests.** T-TOOL-8, T-TOOL-12.

### H.10 The knowledge provider

- [ ] **Goal.** Search of the documentation and of the pattern index, with
      research as a child profile.
- **Read first.** Tool providers: "The knowledge provider". Ledger G:
  G-024, G-025.
- **Needs.** H.7, and the stand-in for the pattern index that the kit of
  H.2 holds. The provider sends the index signed requests (TOOL-34) and
  its test runs against the stand-in, so this package waits on no index.
  An index of this engine's patterns has no owner in the plan, and
  "Changes this asks of the specification and the plan" lists it.
- **Files owned.** `runtime/core/harness/knowledge/`.
- **Tests.** T-TOOL-17.

### H.11 The browsing provider

- [ ] **Goal.** Browsing tasks as TOOL-35 to TOOL-38 say, with the roles as
      child profiles.
- **Read first.** Tool providers: "The browsing provider".
  `runtime/cf-harness/README.md`, "A browser host" and "Browser sessions".
- **Files owned.** `runtime/core/harness/browsing/`, and the kit's browser
  host.
- **Rules.** This package states which tier holds its scenarios.
- **Tests.** T-TOOL-11.

### H.12 What CFS builds against

- [ ] **Goal.** What CFS needs in order to move its tools and its callers:
      a reference endpoint, the committed schemas as a release it can
      generate from, and the scenarios of T-TOOL-9, T-TOOL-10, and
      T-TOOL-13 packaged to run against an endpoint CFS supplies.
- **Read first.** Tool providers: "External tools". Harness runs and
  records: "The control protocol". Ledger G: G-021 to G-023, G-064.
- **Files owned.** `runtime/core/harness/reference-endpoint/`, and the
  release of the schemas.
- **Done when.** The reference endpoint serves a tool that waits on a
  person, a run uses it with no name of a product in any message, and the
  packaged scenarios pass against it from outside this repository's
  workspace.

### H.13 The worker

- [ ] **Goal.** A request from a pattern becomes a session and a result row
      (RUN-15, RUN-27).
- **Read first.** Harness runs and records: "The worker". Effects and
  agents: "The agent harness".
- **Files owned.** The worker's module,
  `runtime/core/harness/cf-harness/src/worker.rs`, which H.5 leaves to
  this package, and a fixture pattern that holds requests.
- **Tests.** T-RUN-12, and the third path of T-RUN-1.

### H.14 The console

- [ ] **Goal.** The console's pages as a caller of the control protocol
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
- **Files owned.** The record of figures, the conformance statement, and
  the list of what the cutover removes: `runtime/cf-harness`,
  `runtime/agent-runner`, the harness's export of `runtime/pattern-index`,
  the runner's record of an agent run, and the kit's adapter for today's
  harness. This package removes none of them and does not wait on M12.
  [M12.5](m12-cutover.md) removes them, and it waits on Gate H.
- **Tests.** T-HTEST-3, T-HTEST-4.
- **Done when.** The gate of module 29 holds and a person has decided.

### H.16 What the engine adds

- [ ] **Goal.** The nine rows of
      [What this asks of the engine](../../specs/compiled-row-runtime/26-agent-harness.md#what-this-asks-of-the-engine)
      are stated by the modules they belong to and built by the lanes that
      own those modules.
- **Read first.** That section, and "Rulings needed" of the same module.
- **Files owned.** None in the harness. Each row is a change to the module
  and the crate it names.
- **Rules.** A row that states what CFC decides goes through
  [the correspondence procedure](../../development/cfc-spec-correspondence.md)
  and is built as proposed and marked until it is ruled.

  | Row | Owner | Needed by |
  | --- | --- | --- |
  | A bound on what an agent's session writes, as a feature the server lists | The core lane, module 22 | H.7, H.8 |
  | A label with a verb's result | The contracts lane, module 20 | H.7 |
  | A label for a description | The ruling of module 08's row | H.7 |
  | Labels a client can compute with | The contracts lane, module 09 and the client library | H.7 |
  | Where a proposal is kept, and how a description says a verb needs a person | The contracts lane, modules 10 and 19 | H.7 |
  | What the harness's sink does with a request, and the pattern that holds requests | The core lane at M9, module 10 | H.13 |
  | Which instances an agent made | The core lane, module 13 | H.7 |
  | Checking a `PromptSlotBound` record, the `PromptSlotInfluence` atom, and the label of an external ingest | The core lane, the kernel crate | H.3, H.9 |
  | A client library that links no server | The contracts lane | H.7 |

  No package of those lanes holds these rows yet.

- **Done when.** Each row has a requirement with a number in its module
  and a test in that module's list.

## What CFS changes

CFS changes at the cutover, and this lane gives it what to change against
(H.12). None of this is work in this repository.

| Today (ledger G, G-064) | After |
| --- | --- |
| Starts `deno run` on six entry points, with labs vendored as a workspace | Starts the `cf-harness` binary of a release |
| The Loom host, the batch adapter, the chat service on standard input and output, the jobs socket | The control protocol, on a socket or on standard input and output |
| Hand copies of the chat protocol's constants, the manifest's builder, the job fields, and two readers of a run's files | Readers and writers generated from the committed schemas, and `export` |
| The Loom run manifest | The caller's record (RUN-11) |
| Eleven Loom tools and the Weaver's actions, compiled into labs | Tools of a tool endpoint that CFS serves |
| The command endpoint with a run identifier as its only header | The same endpoint, on the protocol of TOOL-40, with a secret |
| Prompts sent as text with a role | Prompt parts with evidence from a surface the configuration names (AGENT-50, RUN-26) |
| The browser stream relayed through the jobs socket | A browser host address in the profile |
| `profiles.json` in the agent runner's schema | Profiles in the schema of RUN-13 |
| A second derivation of which sandbox runtime is chosen | `describe` |

## The gate

**Gate H.** The conditions of
[the gate of module 29](../../specs/compiled-row-runtime/29-harness-targets-and-conformance.md#the-gate)
hold, the result is recorded, and a person decides. M12.5 of
[the cutover](m12-cutover.md) waits on this gate and does not remove
today's harness before it.

## Changes this asks of the specification and the plan

This lane's pull request adds modules 26 to 29 to the specification's
module table and to its catalog of tests, adds D48 as proposed, names
ledger G beside the other ledgers, and lists this lane in the plan. It makes
no other change. These remain to be made:

- **The nine rows of H.16.** Each needs a package in the lane that owns
  its module, and eight of them add a requirement to a module of the
  engine.
- **The decision register.** Give D48 a row, with what it replaces.
- **D35.** Its last sentence keeps the agent harness on the TypeScript row
  client. With D48 ruled, the sentence names the mount and the shell
  alone.
- **[The launch path](launch-path.md), "Deno when the harness runs".** It
  records the ruling of 2026-12-13 that the harness stays a Deno program.
  With D48 ruled, it records that ruling as replaced, and its commands
  start the binary. The settings it names are kept (RUN-21), and the
  directory it gives to proposals goes away with H.16's row.
- **The specification's table of what is replaced and kept.** The row for
  `runtime/cf-harness` says "Kept as a surface". It becomes "Replaced by a
  Rust program", with modules 26 to 29.
- **Module 24, "The agent harness".** Add the rows that external tools
  serve for CFS and the Weavers, and point the existing rows at TOOL-13 to
  TOOL-20.
- **Module 10, EFFECT-49.** It says an agent's events carry "its own
  principal and integrity", and IDENT-13 says the person's. Make it agree
  with IDENT-13, and point "as its specification states" at AGENT-26 to
  AGENT-34.
- **Module 08, "Rulings needed".** Add the five rows of the agent harness
  module.
- **C.16.** Replace its goal with a pointer to H.7, or keep it as the
  adapter that H.7 reads and M12 deletes.
- **M9.6.** "The harness's adapter" becomes the Fabric provider of H.7 and
  the worker of H.13.
- **M12.** Add the removals H.15 lists to what M12.5 removes, and make
  M12.5 wait on Gate H.
- **The pattern index.** `runtime/pattern-index` indexes patterns of
  today's engine. No package of the plan serves an index of this engine's
  patterns. Name the package that does. The knowledge provider of H.10
  is built and tested without it, and its search of patterns returns
  nothing useful in a deployment until that package is done.
- **The agent harness specifications.** The first implementation profile
  and the paths the conformance document cites move to the new harness at
  the cutover. AH-CFC-1 names "the runner" as the owner of labels, and that
  becomes the engine's server.
