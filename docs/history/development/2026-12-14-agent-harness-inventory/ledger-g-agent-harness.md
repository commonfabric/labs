---
status: historical
created: 2026-12-14
archived: 2026-12-14
reason: "Inventory of 2026-12-14 of what the TypeScript agent harness does, how it is layered, and how the Common Fabric Service drives it, read from labs main, the compiled row runtime's implementation branch, and cfs; kept as the evidence the specification's failure tables cite as G-NNN."
---

# Ledger G: what the agent harness does, and where its layers are crossed

Subject: `runtime/cf-harness`, the packages beside it (`runtime/agent-runner`,
`runtime/pattern-index`), and the interfaces through which the Common Fabric
Service (CFS, whose product is Loom and whose client is the Weaver) drives
them. Each entry is one thing the harness does or one property of how it is
built that modules 26 to 29 of
[the compiled row runtime specification](../../../specs/compiled-row-runtime/README.md)
had to cover.

This ledger continues the numbering scheme of
[the lessons record](../2026-12-09-compiled-relational-runtime-prototype/lessons.md)
and ledgers A to F. Entry numbers are grouped by area, and the numbers
between groups are not used: G-001 to G-009 structure, G-021 to G-027 tools
and what they reach, G-041 to G-047 the binding to a space, G-051 to G-059
labels, G-061 to G-067 hosts and what CFS depends on, G-081 to G-084
performance, G-091 to G-094 tests, gates, and rulings.

## Sources

- `commonfabric/labs` main at `6ace734c1d`. A citation with no prefix is a
  path in this snapshot, under `runtime/cf-harness/` unless it starts with
  another package's directory.
- The implementation head: pull request #10529, branch `compiled-row/v2`, at
  `619d273d2e`. Cited as "implementation head".
- `commonfabric/cfs` at `aaf1454`. Cited as "cfs". It pins labs at
  `c09e9accef`, which is 68 commits ahead of the labs snapshot read here.

## How it was read

Four readers each took one slice: the loop, sessions, model access, and the
command line; the binding to a space and label enforcement; the tools and
the subsystems behind them; and the console, the audit, the neighboring
packages, and cfs. The four large files (`src/prompt-loop.ts`,
`src/engine.ts`, `src/cli.ts`, `src/interactive-chat-service.ts`) were read
by their imports, their exported names, and their main control flow, and not
line by line. Line counts are of `.ts` and `.tsx` files as `wc -l` counts
them.

An entry marked "not traced" states something a reader found by search and
did not follow through every caller. Nothing in this ledger was run, apart
from the two commands of G-081.

## Summary by area

| Area | Entries | What they show |
| --- | --- | --- |
| Structure | G-001 to G-009 | The loop knows each tool by name, tools are a closed list, and product and deployment values are in general code |
| Tools | G-021 to G-027 | Four channels leave the process, each with its own shape, one of them unauthenticated, and three places evaluate TypeScript in the process |
| Binding to a space | G-041 to G-047 | The harness embeds a runtime, compiles and renders patterns, and signs as the person |
| Labels | G-051 to G-059 | Most enforcement is the harness's own, the label arithmetic is the runner's, and five paths are not covered |
| Hosts and CFS | G-061 to G-067 | Six programs start a run, three of them in the harness's process, and CFS keeps hand copies of five formats |
| Performance | G-081 to G-084 | A first start costs 1.25 s and 440 MiB and each later start 0.44 s and 195 MiB before a run exists, and the transcript is rewritten whole on every message |
| Tests and gates | G-091 to G-094 | Nearly every test reaches TypeScript internals, and one gate names source paths |

## Structure

### G-001 Size

- Found: `src/` holds 95,504 lines in 220 files. `test/` holds 209,183
  lines of TypeScript in 316 files and `audit/test/` 6,235 in 12, and 296
  of those files are test files. `console/`
  holds 16,392 lines, `audit/` 12,483, and `scripts/` 5,863. By area of
  `src/`: `tools/` 22,720, `contracts/` 10,903, `sandbox/` 5,195,
  `browsing/` 4,430, `model/` 3,491, `research/` 2,559, `auth/` 1,931,
  `skills/` 1,878, `pattern-index/` 1,734, and 37,149 in the files at the
  top of `src/`. The four largest files are `prompt-loop.ts` (7,546),
  `cli.ts` (4,512), `engine.ts` (3,524), and `interactive-chat-service.ts`
  (2,835). `runtime/pattern-index` holds about 6,460 lines.
- Answered by: AGENT-1, and the table "What is replaced and what is kept" of
  module 26.

### G-002 The loop knows each tool by name

- Found: `src/prompt-loop.ts` imports 17 modules of `src/tools/` and
  compares a tool's name with a literal 58 times, for 24 tools. The
  comparisons decide how an output becomes what a model sees
  (`prompt-loop.ts:5997-6484`), which label a result adds to the
  conversation (`:6337`, `:6365`), whether handle tokens in the arguments are
  resolved (`:4875-4879`), how an input is summarized in a policy record
  (`:909`), and whether a call ends the turn or starts a child run (`:5353`,
  `:5513`). `src/engine.ts:387-490` holds a map of input and output types
  per tool.
- Answered by: AGENT-2, AGENT-16, TOOL-2, TOOL-6.

### G-003 Tools are a closed list

- Found: `BuiltinToolId` is a union of 48 names
  (`src/contracts/tool-descriptor.ts:3-51`). `src/tools/registry.ts:68-125`
  builds two fixed tables by direct import. Nothing registers a tool from
  outside. What a run is offered is decided by one boolean for each
  subsystem (`tool-descriptor.ts:255-294`).
- Answered by: TOOL-1, TOOL-3, TOOL-4.

### G-004 A tool is a descriptor and a function

- Found: `HarnessToolDefinition` is a descriptor, an optional descriptor for
  a sandbox runtime, an optional effect class for one call, and `invoke`,
  which returns the tool's raw output (`src/tools/types.ts:457-486`).
  Everything else a caller of a tool has to know is in the loop (G-002).
- Answered by: TOOL-2, TOOL-6.

### G-005 One context type holds every subsystem's fields

- Found: `HarnessToolContext` (`src/tools/types.ts:69-438`) holds the
  sandbox, the session of a space, the pattern index, research, skills, the
  browser host, client actions, and the three Loom configurations, and every
  tool receives all of it.
- Answered by: TOOL-5.

### G-006 Records depend on implementations

- Found: `src/contracts/run-report.ts` imports `diagnostics`, `run-state`,
  `task-classification`, `model/client`, and `config`. `src/run-state.ts`
  imports `diagnostics.ts` as a value, and `diagnostics.ts` imports
  `tools/web-fetch.ts` and `tools/file-errors.ts` as values, so the model of
  a run's state depends on two tools. `src/engine.ts` and
  `src/tools/registry.ts` import each other.
- Answered by: AGENT-1, RUN-17.

### G-007 Product types are in general records

- Found: `HarnessRunManifest = LoomRunManifest`
  (`src/contracts/run-manifest.ts:117`), and the type of a credential's
  owner is defined in that file and imported by `src/model/client.ts`. The
  chat protocol holds `loomId` (`src/contracts/interactive-chat.ts:206`) and
  `loomLocalHostBinding` (`:426`, `:655`). Of 220 files in `src/`, 61 name
  Loom or the Weaver. The files that exist only for them hold about 9,200
  lines: `loom-local-host*.ts`, `loom-authoring.ts`, `loom-retrieval.ts`,
  `loom-commands.ts`, their tool files, `tools/weaver-action.ts`,
  `client-actions/`, and `contracts/client-{action,command}.ts`.
- Answered by: AGENT-2, RUN-11, TOOL-46.

### G-008 Values of one deployment are compiled in

- Found: the default gateway address is a staging host
  (`src/config.ts:47`) and the default model is named at `:50`. The model of
  the web search profile is named in `src/contracts/subagent.ts:30`. A price
  table is in `src/model/usage.ts:145-175`. The choice between two wire
  formats of a provider is made by whether a model's name starts with `gpt-`.
  `src/checkout.ts` searches upward for a labs checkout.
- Answered by: AGENT-6, AGENT-21, AGENT-23.

### G-009 Request attribution is a process global

- Found: `src/provenance.ts:222` holds the current attribution in a module
  variable that `src/cli.ts:3778` sets and `src/gateway/openai-client.ts`
  reads. Two runs in one process share it.
- Answered by: AGENT-24.

## Tools and what they reach

### G-021 Four channels leave the process, each with its own shape

- Found: a host command endpoint over HTTP, `GET <url>/commands` and
  `POST <url>/command` (`src/loom-commands.ts:180-235`, `:394-400`).
  Client actions, as a chat event the client responds to with
  `resolve_client_action` (`src/contracts/client-action.ts`,
  `src/contracts/client-command.ts:252-445`). A browser host, as JSON
  operations sent as server-sent events, with results returned by POST
  (`console/browser-host.ts:1-24`, `src/contracts/browser-host.ts`). The
  `loom` command of cfs, started with an argument list
  (`src/loom-authoring.ts:209-230`, `src/loom-retrieval.ts:567-656`).
- Answered by: TOOL-39 to TOOL-46, TOOL-35.

### G-022 The command endpoint takes no credential

- Found: a request to the command endpoint carries `Accept`,
  `Content-Type`, and `X-Loom-Agent-Run-Id`, and nothing else
  (`src/loom-commands.ts:306-322`, `:51`). The harness sends no credential
  and checks none of the endpoint's. The responses of this endpoint carry
  labels the harness accepts.
- Answered by: TOOL-8, TOOL-41.

### G-023 Eleven tools of one product are compiled in beside a general mechanism

- Found: `list_commands` and `run_command` reach any catalog the command
  endpoint serves. Eight Loom retrieval tools
  (`src/tools/loom-retrieval.ts`) and three Loom authoring tools
  (`src/tools/loom-authoring.ts`) are compiled in beside them and start the
  `loom` command. `run_command` already runs `loom.compose`
  (`src/tools/loom-commands.ts:79-107`). cfs
  `docs/development/reference/architecture/agent-stack.md:41` says: "Do not
  add a `loom` CLI path, command-family switch or product-specific filter to
  Labs".
- Answered by: AGENT-2, TOOL-39, TOOL-46.

### G-024 Three places evaluate TypeScript or JavaScript in the process

- Found: research checks the syntax of an example with the TypeScript
  compiler (`src/research/admission.ts:333`). The gate before a pattern is
  published starts a second runtime and renders the pattern
  (`src/pattern-index/probe-runtime.ts:76-102`,
  `src/pattern-index/publish-render-gate.ts:89-90`). A skill's script runs
  under Deno, in the sandbox or on the host
  (`src/tools/run-skill-script.ts`).
- Answered by: AGENT-4, AGENT-5, TOOL-31, TOOL-34.

### G-025 One tool holds a model loop of its own

- Found: `research` runs a bounded loop of model requests inside one tool
  call (`src/tools/research.ts`, `src/research/runner.ts`), with its own
  tools over the documentation corpus and the pattern index. The loop
  compares on its name five times (G-002).
- Answered by: AGENT-44, TOOL-33.

### G-026 The sandbox driver

- Found: one container per call is started with `runsc run --bundle`, and a
  named session is an attached `runsc run` with `exec` per call, at most
  eight sessions. A call's context goes in on descriptor 3 and its result
  comes out on descriptor 4. Deno cannot pass those descriptors, so a shell
  wrapper opens them (`src/sandbox/runsc.ts:2071-2149`). The driver imports
  two path functions from the memory package (`runsc.ts:1`). The preview of
  a pattern is inside the driver (`runsc.ts:1540-1639`), and
  `src/engine.ts:1486` tests the sandbox's class to find it.
- Answered by: TOOL-21 to TOOL-26.

### G-027 The web tool has its own client

- Found: `src/tools/web-fetch.ts` (1,941 lines) speaks HTTP/1.1 over
  `Deno.connect` and `Deno.startTls`, so that the address it checked is the
  address it connects to. It classifies addresses
  (`src/network-address.ts`), decodes chunked bodies, and turns HTML into
  text with regular expressions.
- Answered by: TOOL-27, TOOL-28.

## The binding to a space

### G-041 The harness embeds a runtime

- Found: `src/fabric-session.ts:153` calls a function it was given, which
  is `PiecesController.initialize` unless a test replaces it. That opens
  storage against the deployment's memory host and constructs a
  `Runtime` (`runtime/piece/src/ops/pieces-controller.ts:268-410`). A run's
  children share it (`src/prompt-loop.ts:6792-6794`).
- Answered by: AGENT-4, TOOL-13.

### G-042 The harness compiles and instantiates patterns

- Found: `run_pattern` compiles source (`src/tools/run-pattern.ts:1187`) or
  an indexed pattern (`:1154`, `:1176`) and instantiates it (`:1362`).
  `call_verb` loads and starts the piece's pattern in this runtime before it
  sends the event (`src/tools/call-verb.ts:392`).
- Answered by: AGENT-4, TOOL-18.

### G-043 The harness renders in a second runtime

- Found: see G-024. `src/tools/run-pattern.ts:1844-1935` drives the gate.
- Answered by: AGENT-4, TOOL-18.

### G-044 A result is written through the embedded runtime

- Found: `src/result-writer.ts:919-1048` opens a transaction on a `Runtime`
  it is given, writes the result under labels, and sets the transaction's
  implementation identity. Only `runtime/agent-runner` uses it.
- Answered by: RUN-15, TOOL-14.

### G-045 The harness signs as the person

- Found: `src/identity-key.ts:4-5` loads the key a run is given. There is no
  delegation. Ledger E records the same at E-064.
- Answered by: TOOL-13, and IDENT-13 to IDENT-17.

### G-046 A row adapter exists on the implementation head

- Found: on the implementation head `runtime/cf-harness/src/row-adapter/`
  holds 2,285 lines in ten files that are not tests. It opens a session,
  builds tools from a description, derives an event's identifier from a tool
  call, keeps a table of handles, and stores proposals. Its label types are
  imported from `@commonfabric/runner/cfc` (`row-adapter/mod.ts`), the
  package the engine replaces.
- Answered by: AGENT-3, TOOL-13 to TOOL-20.

### G-047 The Rust client library depends on the server

- Found: on the implementation head `runtime/core/client/Cargo.toml` lists
  the `server`, `exec`, and `compiler` crates as dependencies. A program
  that links the client library links them.
- Answered by: an open question of module 26.

## Labels

### G-051 Fourteen places enforce labels, and three repeat the runtime's decision

- Found: the runtime also makes these three decisions: the session's
  ceiling on reads (`src/fabric-session.ts:111-165`), the check before a
  value from a space enters a tool result
  (`src/tools/run-pattern.ts:535-550`, `src/tools/read-value.ts:245-343`),
  and the report of which enforcement is on (`src/cfc-posture.ts`). The
  other eleven are the harness's own: the conversation's label
  (`src/contracts/cfc-model-context.ts:281-364`), what a sandboxed process
  read (`src/cfc-observation-policy.ts:43-125`,
  `src/sandbox/runsc-cfc-result.ts`), labels the harness gives to web
  content (`src/cfc-web-fetch.ts:28-72`), what may be sent to a site
  (`src/cfc-browsing.ts:195-360`), which prompt slot authorizes a side
  effect (`src/prompt-loop.ts:3170-3290`), the label a sandbox call's
  arguments carry (`src/engine.ts:3176-3258`), that a handle is held
  (`src/tools/call-verb.ts:355-371`), that a value returned to a destination
  fits (`src/tools/handle-values.ts:262-283`), what a model view leaves out
  (`src/prompt-loop.ts:6170-6230`), a child's ceiling
  (`src/prompt-loop.ts:6881-6887`), and the shape of a label that was stored
  (`src/cfc-label-shape.ts`).
- Answered by: AGENT-26 to AGENT-34, TOOL-8, TOOL-15.

### G-052 The label arithmetic is the runner's

- Found: files under `src/`, `console/`, `audit/`, and `scripts/` import
  `@commonfabric/runner/cfc` 93 times, and the general tools (`bash`, the
  file tools, `web_fetch`) are among the importers. The schema validation
  and reduction the harness uses for structured results is
  `runtime/runner/src/cfc/schema-sanitization.ts`, 2,427 lines.
- Answered by: AGENT-3.

### G-053 The conversation's label does not reach a write to a space

- Found: among the files of `src/tools/`, only `pattern-preview.ts`,
  `read-file.ts`, `view-image.ts`, `web-fetch.ts`, and `types.ts` name
  `cfcModelContext`. No tool that writes to a space reads it, so a value a
  model writes there carries no label for what the model had read.
- Answered by: AGENT-29, TOOL-5, and a row of "Rulings needed" in module 26.

### G-054 Four tools take an address a model composed

- Found: `resolvePiece` (`src/tools/piece-source.ts:617-650`) parses a
  reference and checks that its space is admitted, and does not check that
  the run holds a handle for it. `firstUnheldReference` is called only in
  `src/tools/call-verb.ts:367`. The four tools are `read_piece_source`,
  `revise_piece`, `assign_slug`, and the link inputs of `run_pattern`. Not
  traced: whether something before dispatch refuses an address a model wrote
  itself.
- Answered by: AGENT-35, AGENT-36.

### G-055 A failing handler's text reaches the model unmeasured

- Found: `src/tools/call-verb.ts:398-403` is marked `SHORTCUT (2026-10-12)`
  and says so.
- Answered by: AGENT-31.

### G-056 A verb's description reaches the model as its author wrote it

- Found: `src/tools/describe-handle.ts:796-803` is marked
  `SHORTCUT (2026-10-12)` and says so. Every other schema this tool shows is
  reduced to its structure.
- Answered by: AGENT-8, TOOL-16.

### G-057 A value behind a handle is sent out with no check of its label

- Found: the comment at `src/tools/handle-values.ts:118-123` says that
  governing what happens to a resolved value "is the labels' job on the read
  side, and it is not yet wired".
- Answered by: AGENT-38, TOOL-37.

### G-058 Handles are minted by a regular expression over tool output

- Found: text that has the form of an address is found in a tool result on
  its way to a model and replaced with a token
  (`src/prompt-loop.ts:5104-5113`). The same step also mints a token for
  a structured link object in a result. On the way in, nine tools are exempt
  from resolving tokens (`:4872-4888`).
- Answered by: AGENT-35, TOOL-7.

### G-059 A model may be shown only public values from a space

- Found: the ceiling of the check before a value enters a tool result is the
  empty list (`src/tools/run-pattern.ts:535-550`). Not traced: whether any
  path releases more to a model.
- Answered by: AGENT-26, AGENT-27.

## Hosts and what CFS depends on

### G-061 Six programs start a run

- Found: the batch command (`src/main.ts`). The chat service on standard
  input and output (`src/interactive-chat-stdio.ts:921`). The Loom host
  (`src/loom-local-host-main.ts`), which wraps both. The console, which
  holds a chat service in its own process (`console/server.ts:3199`). The
  agent runner, which calls `runCfHarnessCli(argv, deps)` in its own process
  (`runtime/agent-runner/src/harness-job.ts:808`), so the argument grammar
  and `RunCfHarnessCliDependencies` (`src/cli.ts:463`) are an embedding
  interface. cfs `preparation_web.ts`, which imports the engine as a
  library to run one tool.
- Answered by: RUN-1, RUN-3, RUN-6.

### G-062 The console is built on modules the package does not export

- Found: `console/` imports 54 modules of `src/` by relative path, and 25 of
  them are absent from the package's export map. `console/src/live-view.ts`
  brings `src/tools/browser.ts` into the browser bundle. It reads a run's
  files from disk (`console/run-store.ts:253-265`).
- Answered by: RUN-22.

### G-063 Three state machines for a unit of work

- Found: a batch run (`src/run-state.ts`, files under one directory per
  run), a chat session with turns (`src/sqlite-session-store.ts:46-87`,
  three tables), and a local job
  (`runtime/agent-runner/src/local-jobs/store.ts`, a second SQLite file,
  with profiles, idempotency, follow-up messages, and a relay for the
  browser host).
- Answered by: RUN-3, RUN-9, RUN-16.

### G-064 What CFS depends on, and what it copies

- Found: fifteen interfaces. Process entry points with their flags and
  environment: `main.ts --describe-capabilities`, `main.ts config` and
  `auth`, `loom-local-host-main.ts batch` and `interactive`, and
  `cf agent runner`. The chat protocol on standard input and output. The
  run manifest file. The session database's tables. The profiles file. The
  HTTP interface on the jobs socket. The files of a run. The harness's home
  directory. The command endpoint and the `loom` command the harness calls
  back. The console's launch and its HTTP interface. The pattern index's
  helper command. A handful of TypeScript imports. The sandbox's store and
  environment. cfs holds hand copies of five of them: the chat protocol's
  constants (cfs `cf_harness_chat_stdio.py:44-47`, `:188-219`), the
  manifest's builder (cfs `harness_batch.py:1492-1530`), the job
  interface's field sets (cfs `agent_jobs.py:1-60`), two readers of a run's
  files (cfs `agent_job_transcript.py:200-270`, `loom_ops_console.py`), and
  a second derivation of which sandbox runtime is chosen (cfs
  `cf_harness_sandbox_probe.py`).
- Answered by: RUN-6 to RUN-9, RUN-17, RUN-18.

### G-065 CFS starts the harness with Deno and vendors labs as a workspace

- Found: every entry point of G-064 is started with `deno run`. cfs fetches
  labs at a pinned commit into `vendor/labs/` and mirrors its packages in
  its own workspace (cfs `vendor/config/vendors.json`, `deno.json`).
- Answered by: AGENT-5, RUN-1.

### G-066 Three packages import small things from the harness

- Found: `runtime/toolshed/lib/gateway-provenance.ts:1-22` imports
  `cf-harness/provenance` for the names of request headers.
  `runtime/agent-runner` imports `cf-harness/console/sse`.
  `base/llm/src/types.ts:61` holds a type tag named for the harness.
- Answered by: AGENT-24, RUN-17.

### G-067 Three output forms of one run

- Found: a batch run prints its final text, writes a result file when asked
  (`src/cli.ts:2928`), and with `--stream-events` prints lines for a person
  that are not JSON (`:3157`). The chat service sends typed events. A local
  job has a third event stream.
- Answered by: RUN-9.

## Performance

### G-081 Starting the program

- Found: on 2026-12-14, on an Apple M5 Max with Deno 2.9.8, run from
  `runtime/cf-harness`: `deno run -A src/main.ts --describe-capabilities`
  took 1.25 s and 440 MiB of resident memory on its first run, and 0.44,
  0.49, 0.44, and 0.43 s with 190 to 196 MiB on the next four. `--help` took
  0.51 to 0.56 s. `deno eval '0'` took 0.02 s and 29 to 30 MiB. Wall time
  and maximum resident set size are as `/usr/bin/time -l` reports them. No
  run was started and no model was called.
- Answered by: the targets of module 29.

### G-082 The transcript is rewritten whole on every message

- Found: `persistTranscript` writes the whole of `transcript.json` to a
  temporary file and renames it (`src/artifacts.ts:245-249`, `:94-101`). The
  loop calls it at ten sites (`src/prompt-loop.ts:4268` to `:4817`), after
  each message. The bytes a run writes therefore grow with the square of the
  number of its messages. No figure was taken.
- Answered by: AGENT-45, HTEST-4.

### G-083 Every job runs in one process

- Found: a local job runs in the agent runner's process (G-061), and a
  child run is a loop in its parent's process. One process's memory holds
  every transcript of every job it is running.
- Answered by: AGENT-43, HTEST-3.

### G-084 Nothing measures the harness's own time

- Found: the scripts under `scripts/` count the use of the pattern index
  from a run's files and assemble prompts. None reports how long the harness
  takes between a model's response and the next request, or per tool call.
- Answered by: HTEST-1, HTEST-5.

## Tests, gates, and rulings

### G-091 Nearly every test reaches TypeScript internals

- Found: of 296 test files, 12 start a process, 17 drive the command line in
  the test's process, 34 construct a runtime, and 44 use a scripted model.
  The largest are `test/prompt-loop.test.ts` (13,583 lines) and
  `test/cli.test.ts` (10,294).
- Answered by: HTEST-8 to HTEST-16.

### G-092 The audit reads a run's files and nothing else

- Found: `audit/` checks clauses AUD-1 to AUD-25 against the files of one
  run. It imports types and three validators from `src/contracts/`. It runs
  nightly (`.github/workflows/cfc-properties.yml:46-83`, at the root of the
  repository). The package's
  `README.md:4282-4283` says no job runs it, which the workflow contradicts.
- Answered by: RUN-19, HTEST-13.

### G-093 One gate names TypeScript paths

- Found: `tasks/check-cfc-correspondence.ts:115-118`, at the root of the
  repository, selects the harness's
  label code by path: `src/cfc-*.ts`, `contracts/cfc-*.ts`,
  `sandbox/runsc-cfc-result.ts`, and `console/display-ceiling.ts`. The
  repository's `AGENTS.md` lists the same paths.
- Answered by: AGENT-3, and package H.8 of the harness lane.

### G-094 A ruling of the day before

- Found: `docs/plans/compiled-row-runtime/launch-path.md`, under "Deno when
  the harness runs", records: "Ruled by the owner on 2026-12-13: the harness
  stays a Deno program." D35 as proposed keeps the harness on the TypeScript
  row client. On 2026-12-14 the owner asked for a specification of the
  harness in Rust, with the deployment and CFS changing at the same time.
- Answered by: D48.
