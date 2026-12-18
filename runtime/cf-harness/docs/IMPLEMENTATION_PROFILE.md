# cf-harness Implementation Profile

Status: draft conformance statement\
Profile date: 2026-09-03\
Implementation revision: Labs `889e34c55a`

The [system map](system-map/README.md) moves in lockstep with this
implementation profile.

This document describes `@commonfabric/cf-harness` against the draft Common
Fabric
[Agent Harness specifications](../../../docs/specs/agent-harness/README.md). It
is deliberately more conservative than the feature list: protocol presence does
not imply full conformance or external dependency health.

The classes below are the labs `AH-*` conformance classes defined in
[03-conformance.md](../../../docs/specs/agent-harness/03-conformance.md). They
are not CFC implementation profiles, and claiming one is not claiming the other.
What this package claims against the CFC specification's own profiles is stated
separately, under
[Relationship to the CFC implementation profiles](#relationship-to-the-cfc-implementation-profiles).

## Claimed classes

| Class         | Status                                                     | Evidence boundary                                                                                                                                                                                                                                                                                                                                                                                                   |
| ------------- | ---------------------------------------------------------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Core batch    | implemented; provisional conformance                       | Package unit tests cover configuration, lifecycle, context management, tools, handles, attachment integrity, artifacts, resume, and diagnostics. Real `runsc`, Fabric, and other external-runtime behavior requires integration tests.                                                                                                                                                                              |
| Delegation    | implemented; experimental                                  | Unit tests cover profiles, fresh child context, retained child artifacts, and sanitized/structured return handling. A child inherits its parent's model-context label, and its return brings the child's label back into the parent's, since whatever crosses was derived from what the child observed. Children run together only when one model turn starts them; nothing schedules or budgets them across turns. |
| Interactive   | implemented; experimental                                  | NDJSON v1 and SQLite-backed sessions/turns/events/replay are covered by package and Loom adapter tests, including crash-restart regressions that reconstruct a service from the same SQLite store at each mid-tool fault point and assert the transcript the next turn is given. The protocol is not yet declared stable.                                                                                           |
| CFC transport | partial; reduced assurance in current product integrations | Prompt-slot, invocation-context, model-influence, mediation, and deny/recovery behavior are tested. Loom still selects `observe` because trusted mediation is not wired end to end.                                                                                                                                                                                                                                 |

## Relationship to the CFC implementation profiles

The CFC specification defines three implementation profiles in
`cfc/18-runtime-implementation-profiles.md`. This package's position on each:

| Profile                   | Position                                                                                                                                                                                                                                                                                                                                                                                                                     |
| ------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `CfcAgentHarnessProfile`  | **Not claimed.** Which of §18.3.3's obligations are answered is held in [`audit/conformance-manifest.ts`](../audit/conformance-manifest.ts) and printed by `deno task cfc-audit`, so it is not restated here.                                                                                                                                                                                                                |
| `CfcGVisorSandboxProfile` | **Not claimed, and not this package's to claim.** cf-harness runs tools under the sibling gVisor runtime, a `runsc` binary it invokes directly with no Docker, so the profile is in scope for a deployment; the mediation it requires belongs to that runtime, the Common Fabric FUSE daemon, and the runner's label store. Four of §18.2.7's nineteen documentation obligations are this package's, and are answered below. |
| `CfcTrustedRenderProfile` | **Not applicable.** cf-harness has no user-visible render surface. Its outputs are model context, operator terminal lines, and artifact files, none of which is a certified authorship boundary.                                                                                                                                                                                                                             |

Which §18.3.3 obligations are answered, and which are not, is
[`audit/conformance-manifest.ts`](../audit/conformance-manifest.ts) and not this
document. That file holds, per obligation, the obligation in the specification's
words, the status, the code the answer rests on, the audit checks covering it,
and where the work is tracked; `deno task cfc-audit` prints the position on
every run, and the manifest's status is reconciled against those checks'
verdicts so a status nothing tests cannot be asserted.

Stating the statuses here as well would be a second encoding of one truth, and a
consistency check across two copies cannot detect a consistent wrong answer: the
copy nobody runs is the one that goes stale, and a reader has no way to tell
which of two disagreeing documents is right. So this document says where the
position lives and does not restate it. The reading of it is:

```bash
cd runtime/cf-harness
deno task cfc-audit .cf-harness-console/runs
```

The obligation-by-obligation working, with the code each answer rests on, is in
[`docs/history/packages/cf-harness/cfc-profile-conformance-gap-2026-09-03.md`](../../../docs/history/packages/cf-harness/cfc-profile-conformance-gap-2026-09-03.md),
which is a point-in-time record and is not maintained.

The four §18.2.7 obligations that are this package's:

- **Which mounts are CFC-mediated, rootfs, scratch, or out of scope.** Mounts
  are classified as `workspace`, `fabric-fuse`, or `host-bind` and recorded per
  run with host path, sandbox path, read-only flag, mode, and the names a host
  bind hides. That inventory is published and does not carry §18.2.7's
  classification; no mount carries a measured image or rootfs digest.
- **Where the opaque-handle store and label store live.** The handle table is
  session-local, persisted with the run's artifacts, reconstructed across batch
  resume, and never visible to the sandbox, which sees only tokens. The label
  store is the runner's; sandbox labels arrive in the CFC result `runsc`
  reports, which `runsc` writes to a descriptor the driver opens for the call.
- **Which handle scopes, TTLs, revocation behavior, and metadata labels are
  implemented.** Scopes are `invocation`, `run`, and `session` — the spec's
  third scope is named `plan` and is the same idea — and a handle carries an
  optional expiry. No revocation or tombstoning exists and handle metadata is
  unlabeled.
- **How stdout/stderr are prevented from bypassing the trusted runtime.** Raw
  streams return with the CFC result `runsc` reports for the call, which gives
  each stream and the exit status the label of the call's final taint. Each
  reaches the model only where that label fits the run's read ceiling and
  observation policy (`disposeCfcSandboxResult`, §18.3); otherwise the model
  gets an opaque handle. A taint whose label the harness cannot read, such as
  one holding atoms the runner does not recognize, withholds all three as
  opaque; a taint not in runsc's shape at all denies them. The driver carries
  the invocation context and the result on descriptors it opens itself, so there
  is no registration to check: an enforcing run with no CFC policy fails at
  startup rather than degrading silently, and a call that names a sandbox
  session is refused in an enforcing mode, because a session's result cannot
  vouch for everything that reaches the call's output.

The obligation-by-obligation working, with the code each answer rests on, is in
[`docs/history/packages/cf-harness/cfc-profile-conformance-gap-2026-09-03.md`](../../../docs/history/packages/cf-harness/cfc-profile-conformance-gap-2026-09-03.md).
How the `AH-CFC-*` clauses relate to the CFC sections above, and which CFC
obligations no clause carries, is in
[`docs/specs/agent-harness/04-cfc-spec-correspondence.md`](../../../docs/specs/agent-harness/04-cfc-spec-correspondence.md).

## Capability discovery

The machine-readable probe is:

```bash
deno task run -- --describe-capabilities
```

It reports CLI fields, repeatable fields, parent and built-in tools, child
profiles, native model tools, and optional features. Adapters should use this
probe to handle vendor skew.

The probe does not health-check a directly invoked `runsc` or its rootfs,
Browser Access, a model gateway, configured mount sources, or the Fabric session
used by `run_pattern`. Callers must not treat advertised capability as
dependency readiness.

## Trust and execution profile

- Model gateway: either an OpenAI-compatible gateway or the authenticated OpenAI
  Codex subscription transport. Gateway `gpt-*` turns use the Responses API,
  which accepts function tools together with reasoning; provider-native tools
  and non-OpenAI models use chat completions, which cannot serve that
  combination. Codex's `web_search` child instead inherits its parent's model
  and subscription owner and requests hosted Responses web search. Native model
  tools are declared separately in either case, with provider-specific profile
  resolution captured in policy and provenance.
- Provider and credentials: versioned private provider configuration and Codex
  credentials live beneath `CF_HARNESS_HOME`. Provider resolution is explicit; a
  broken Codex binding does not fall back to gateway billing or retention. The
  dedicated local Loom host uses the fixed credential owner `local`, a canonical
  home identity, and the persisted provider/authentication source.
- Execution substrate: a gVisor sandbox reached through one driver, which
  invokes a `runsc` binary directly, with no Docker and with a configurable
  rootfs, CFC policy, and binary. A run can name it; where it names none, macOS
  and Linux take the native runtime from their stores, refusing where that is
  not set up, and every other platform, the Loom local host, and a console
  launched for a Loom instance refuse.
  [Sandbox runtimes](CURRENT_STATE.md#sandbox-runtimes) describes it.
- CFC authority: Common Fabric runner/runtime evidence and the CFC results the
  trusted sandbox runtime reports. Harness-local policy logic is conservative
  transport/enforcement, not the source of label meaning.
- Host execution: no parent-run shell reaches the host. Bounded host-side
  surfaces exist beside the sandbox: the browser child profile's typed `browser`
  tool, which a browser host attached to the run carries out when there is one
  and which is otherwise bound, as allowlisted skill scripts are, to an explicit
  local CDP lease the harness attaches itself; and the `run_pattern` tool, which
  compiles model-authored pattern source and runs it against the configured
  Fabric space over a lazy authorized session. The Fabric identity remains
  outside the sandbox. The session runs pieces in the configured space and
  admits input references from that space or foreign DIDs the operator lists
  with their hosts. The separate `assign_slug` tool registers a piece the run
  holds a handle to in that space's piece list under a caller-chosen slug.
  Neither surface admits arbitrary host commands, and both fabric-session tools
  are present only when a fabric session is configured. Dedicated Loom tools
  additionally invoke three fixed command ids through an operator-configured
  host CLI, using argv and stdin with pinned routing and attribution. This is an
  authority-only host boundary, not a new flow-aware store commit gate; see
  [LOOM_AUTHORING.md](LOOM_AUTHORING.md). The agent result writer
  (`src/result-writer.ts`) is a third trusted host path and not a model tool: a
  host caller invokes it for opt-in progress reports and after a run reaches its
  structured result, and it writes those outputs into the same configured space
  over the same session. Its bounded authority is the session's (AH-TOOL-7). For
  a final result, every handle the result names must be one the run's table
  holds, a cell handle becomes a link and never a copy, a non-cell referent
  becomes a document under the label its tool reported when the result cites it,
  and an uncited referent passes the same write admission in an isolated aborted
  transaction and contributes through an opaque runtime CONTENT-observation
  receipt. Progress reports use `literalStrings: true`: handle tokens remain
  display text, create no links, and cite no referents. Observed non-cell
  referents still contribute through the uncited observation path. In both
  paths, the cells the run observed and any cited referents are read through the
  writing transaction so the runner derives the inline text's label without
  making uncited content durable. The write is attributed to the `agent` builtin
  so the result carries the runtime-minted `LlmDerived` family, and the run's
  observation ceiling is declared as the result document's store policy so the
  runner's commit boundary — not the writer — decides whether the derived join
  fits. A refusal reaches the caller as a typed failure carrying the refusal
  code and the boundary's structured detail, with no label atom in its message.
- Network: the sandbox's network is what limits its destinations, so the limit
  holds for every program in it, at the address actually connected to; the
  `bash` tool inspects no command's text. What the network grants is set per
  launch (deviation 3). A run that forwards no host port and names no network
  has a loopback of its own and nothing more. A Linux run that forwards host
  ports (`CFC_VM_FORWARD_PORTS`) and names no network reaches those ports of the
  host's loopback and nothing else. A launch that sets
  `CF_HARNESS_DOCKER_NETWORK_MODE=bridge` grants the internet beside any
  forwarded ports, as the host reaches it, the host's other addresses and its
  local network included; on macOS only such a run reaches forwarded host ports.
  A launch that sets it to `host` gives the sandbox the host's own network, the
  internet included. `web_fetch` and web child profiles run on the host, under
  their own bounded request policies.
- Gateway attribution: OpenAI-compatible requests carry bounded `x-cf-harness-*`
  and `User-Agent` provenance fields. These contain operational origin labels,
  not prompts, tool content, secrets, or personal identifiers. The Codex
  subscription transport does not use these gateway headers.
- Artifacts and observations: artifacts are retained under an explicit root and
  reserved from normal workspace discovery when the roots overlap. Run-start
  image inputs are integrity-locked. In-run `view_image` observations use
  content-addressed snapshots when an artifact store is present, so regenerating
  the source file does not change an earlier observation. Each persisted tool
  result has a sibling transcript-omission entry naming the omission rule and
  the full artifact's JSON pointer without copying the withheld value. The
  console may join those records for retrospective display; resume and replay
  continue to read only the model-facing transcript.
- Sandboxed steps: `write_file`, `edit_file`, `view_image`, and a `web_fetch`
  call that saves a picture decide what the model sees from what the sandbox
  released (`src/tools/sandbox-exit-status.ts`), not from the raw result, as CFC
  §18.2.4 and AH-CFC-6 require. Under a CFC result, a step's exit status is
  released only where the sandbox observed it under a label the run's read
  ceiling and observation policy admit; a step the sandbox observed ending with
  no exit status is a released failure. Where the tool goes on to use what a
  successful step printed, as `edit_file`'s reads and `view_image`'s read do,
  that output must be observed on the same terms too, and the tool works on the
  text the sandbox released; where the sandbox released only the start of it,
  the tool reports a failure that says so. A failure's error output is released
  only where the sandbox observed it too, the joined label still fits, and the
  tool shows it. With no CFC result, the raw exit status is released only to a
  run in `disabled` or `observe` mode with no read ceiling. A result that
  reveals an outcome, success or failure, carries the label of everything that
  outcome depends on as `outcomeLabel`; the prompt loop adds that label to the
  run's model context (AH-CFC-7) and keeps the field out of the model-facing
  output. Where a step's outcome was not released, the tool runs no later step
  and returns a `withheld` result. That result keeps the raw exit status and the
  sandbox's CFC result in its tool-output artifact, and carries the label of
  whatever the model can infer from being told it, such as an earlier step's
  outcome or a web page's caveats. The prompt loop shows it to the model as a
  typed denial whose handle names that artifact, and records a denied policy
  event (§18.2.4.2, AH-CFC-11); it never reads as a failure, and the run's
  failure records do not count it as one.

## Parent and child surfaces

Current selectable parent tools are `bash`, `read_file`, `view_image`,
`web_fetch`, `read_skill_resource`, `run_skill_script`, `edit_file`,
`write_file`, `delegate_task`, `describe_handle`, `run_pattern`, `call_verb`,
`read_value`, `assign_slug`, `search_patterns`, `record_feedback`,
`search_skills`, `acquire_skill`, `research`, `loom_compose`, `loom_inspect`,
`loom_authoring_context`, and the eight read-only Loom tools `loom_search`,
`loom_page_discover`, `loom_page_inspect`, `loom_page_read`, `loom_people`,
`loom_calendar_list`, `loom_context`, and `loom_profile`, the host-command tools
`list_commands` and `run_command`, plus `submit_result`. Individual runs receive
only their configured subset; `web_fetch` and `run_skill_script` are not in the
ordinary default surface. Optional tools are gated on the backing a run can
supply — a fabric session for `run_pattern`, `assign_slug`, `resolve_piece`,
`call_verb`, `read_value`, and `acquire_skill`, the pattern index for
`search_patterns` and `record_feedback`, configured skills.sh discovery for
`search_skills`, and a resolved documentation corpus or pattern index for
`research`, explicit host Loom authoring configuration for the three authoring
tools, explicit host Loom retrieval configuration for the eight retrieval tools,
an explicit host command endpoint for `list_commands` and `run_command`, and a
configured structured-result schema for `submit_result` — and a tool the run
cannot back is absent from the surface rather than present and failing, so an
explicit allowlist naming it does not conjure it. `run_pattern` additionally
requires the three `--fabric-*` session flags. `browser` exists only as a
built-in used by the authorized browser child profile and cannot be selected as
a parent CLI tool. It sends its typed action vocabulary to a browser host
attached to the run when there is one, and otherwise drives the host
`agent-browser` CLI, with the Browser Access CDP endpoint attached by the
harness rather than written by the model. In neither case does an input name a
session, an endpoint, or a jar.

`submit_result` is how a run returns its structured result without a sandbox
write. It takes the value as its input, validates it with the structured-result
validation the file-based path uses, and the host writes it to the configured
structured-result file, so the post-run validation, the batch metadata, and the
agent result writer read one place. A refused value returns a typed
`invalid_result` error and the model submits again. An accepted value ends the
run after the turn that submitted it; a later valid submission in that turn
replaces an earlier one. A handle token in the value stays a token, because the
token is what the result writer resolves. The tool is admitted at every
enforcement mode and under every prompt-slot role, with the policy reason
`structured_result_return`: its authority is the host's configuration of a
schema (AH-TOOL-4's explicit grant), it is absent from a run configured with
none, and it reaches nothing but that run's own result file. A subagent run is
not offered it. The model writing the file itself remains available to a run
that holds a tool able to. A run that offers the tool, holds no result, and ends
a turn with words and no tool call gets one fixed host notice asking for the
submission, when a turn that still offers tools follows and no message is
pending; a second such turn ends the run without a result. The notice is host
text that carries nothing the run observed, so it adds no observation to the
model context and changes no label.

`report_progress` is the opt-in interim return channel. The host supplies its
publication callback, and the tool is absent without that callback and in child
runs. It accepts a nonempty message of at most 2,000 characters and continues
the run. Its description asks for user-facing milestone reports. Like
`submit_result`, it is admitted under every prompt-slot role, with reason
`progress_return`, because its destination is fixed by the host. For `agent()`
requests the callback writes a separate labeled document through the canonical
agent result writer, retaining literal message text, observed-input influence,
and the model-derived integrity stamp. Attaching the document's link requires
the runner still to own the active, uncancelled attempt. These are host-owned
return boundaries; they grant no general write authority. Their storage writes
remain subject to ordinary CFC commit admission (§18.2.4 and §18.3.3 of the CFC
runtime implementation profile).

`describe_handle` reports the referent's structural schema and path segments,
never its data. It prefers the session Fabric's declared shape when available
and otherwise uses a harness-captured schema, recursively removes value-bearing
and descriptive schema fields, bounds disclosed property names, and scrubs bare
Fabric identifiers. A referent that declares no schema and holds a SQLite
database handle reports that database's tables, and the distinct labels its
columns carry, through the same reduction, which is the one value the tool
reads. An unknown or shapeless token remains an ordinary bounded tool result
rather than a dereference path. A handle to a piece also reports the piece's
verbs: each one's name, its author's description, and the event and result
schemas as the pattern declares them, descriptions included — the one schema
this tool does not reduce to structure, marked as a shortcut where it is built.

`run_pattern` accepts at most 256 KiB of inline source. It resolves whole-string
LLM-friendly link inputs to live cells in the configured space and foreign
spaces whose DID and host the operator admits at startup. It checks declared
inputs, opaque-link containment, and argument schemas before piece creation.
Success returns the result reference and an optional schema-sanitized value
while raw evidence stays in artifacts; the created piece stays out of the
space's piece list. Naming is the separate `assign_slug` tool: it takes a handle
token referring to a piece plus a slug, registers the piece in the list, points
the slug at it, and returns the slug and, when possible, an openable URL.
Cancellation of `run_pattern` stops the created piece. The session separately
records its Fabric CFC enforcement and flow-label posture.

Current child profiles are `default`, `browser`, `web_fetch`, `web_search`, and
`pattern-author`. Each profile supplies an exact tool/network/skill policy.
Parent skills and authority do not transfer implicitly. `research` instead runs
a bounded private model loop with a fixed read-only tool vocabulary over the
operator-provisioned corpus, published pattern index, and safe handle
descriptions. It is not a child profile and cannot be selected through
`delegate_task`. Its exact reads and private transcript remain in artifacts;
only a host-admitted complete or incomplete implementation kit reaches the
caller.

The `pattern-author` profile combines `run_pattern`, `read_file`, `bash`,
`read_skill_resource`, and `research` without workspace writes. It preloads the
available `pattern-dev` and `pattern-schema` skills, runs on the default 32-turn
subagent budget for compile-and-repair loops, and defaults to a discriminated
success/failure return contract whose success arm carries the result reference.
An inherited research kit is starting context; only unresolved items trigger
another focused research call. Sandboxed children inherit the parent's working
directory within their host-backed mounts; host-command children begin at the
engine workspace rather than inheriting a parent directory they cannot resolve.

## Lifecycle and evidence

Runs have stable identifiers and persist run-state, transcript, report,
capability, policy, tool, skill, and child evidence. Signal handling
terminalizes the active run. Product wrappers that create additional process
groups are responsible for forwarding cancellation and reaping the complete
owned group; Loom's batch wrapper implements and tests that integration
boundary.

Gateway Responses turns support server-side context compaction. The default
threshold is 75% of the input budget derived from the model's context window and
maximum output; `--compact-threshold` overrides it and `0` disables compaction.
Lazy budget discovery is bounded by a text-bearing input-size guard. Compaction
items remain transcript evidence, replay starts at the newest compatible
boundary, and function-call/output pairs remain intact. Transient discovery,
compaction, and abort failures are not permanently cached. A child that
overrides its model does not inherit parent provider controls; explicit run-wide
compaction disablement is the exception.

The session-local address handle table maps positively identified cell addresses
to deterministic `cfh:a:` tokens salted per table. Model-bound tool output and
model-authored tool arguments pass through the table before policy evaluation
and dispatch. Bare Fabric IDs are not converted. A delegation explicitly seeds
the child table with only the parent handles named in its goal or context; child
references are resolved at the child boundary and re-minted into the parent
table, while any unheld token-shaped text is scrubbed. Raw artifacts retain
canonical references, and the table is persisted across batch resume and
committed with an interactive session's checkpoint for the next turn's run.

Resume preserves recorded transcript/run configuration and rejects unsupported
new inputs such as image or skill changes. The local Loom host additionally
requires an exact recorded provider, model, authentication source,
credential-owner, and canonical-home binding before provider traffic; legacy,
incomplete, inconsistent, or switched bindings fail closed. This fixed-owner
host is for local single-user Loom. A hosted multi-user adapter must inject an
owner-bound credential resolver. Resume is not a general recovery system for an
in-flight external side effect.

## Delegation observation ceilings

A child shares the parent's fabric session, carries its resolved observation
ceiling, and records that inheritance in its delegation manifest. Resolving an
inherited cell handle measures its stored label through the runtime read guard
before returning payload. Absent a declared ceiling, the child inherits the
owner's view. AUD-23 compares the parent and child runtime records and reports
missing or inconsistent inheritance; it is a regression check, not a
known-defect registration.

## Runtime observation ceilings

The runtime measures cell and transaction payload reads against its own ceiling
met with the session ceiling carried by a served run. Shared query results
retain one labeled materialization under the query's declared contract. Their
array shape carries the join of all row labels, including skipped rows; a reader
outside that label cannot observe payloads, membership, or counts.
Session-scoped queries apply the runtime ceiling during row filtering. Ordinary
cells require concrete clauses because database-owner and current-principal
placeholders resolve only at the SQLite query boundary.

## Known deviations and retirement conditions

1. **Dependency readiness.** The capability probe does not establish health for
   a directly invoked `runsc`, Browser Access, mounts, gateways, or Fabric
   sessions. Owner: `cf-harness` and each product adapter. Retirement: the
   selected run profile has a caller-visible preflight that checks every
   required dependency before the first model turn.
2. **Product `observe` bridges.** Loom selects `observe` for workflows whose
   sandbox output does not yet carry trusted mediation metadata end to end.
   Which mode Loom selects is a fact about an adapter that lives outside this
   repository, so it is stated here on Loom's behalf and is not established by
   anything in this tree; Loom's own conformance statement is the authority for
   it. Owners: Loom plus the cf-harness/CFC integration. Retirement: real
   sidecar evidence is present for every exposed observation and enforcing-mode
   adapter suites pass without opaque-output regressions.
3. **Network authority is a launch-wide grant.** The sandbox's network limits
   every program in it, but what it grants is one setting for the whole launch:
   the host ports it forwards, and the internet under `bridge`. No grant names a
   destination, none is made per run or per child profile, and sandbox egress
   passes through no intent, commit-point check or egress record. A `bridge` run
   reaches the internet as the host does, the host's other addresses and its
   local network included, and on macOS every host port any run on the machine
   forwards into the VM. Owner: `cf-harness`. Retirement: network authority is
   represented and enforced as an explicit, destination-bound profile per run,
   across sandbox and dedicated web tools.
4. **Incomplete opaque-reference boundary.** Address handles cover cell
   addresses but not the reserved value-handle form. Denial-path messages are
   not swapped, and cross-agent transfer exists only across an explicit
   delegation boundary. Shape inspection does not expose values. A return
   referent is dereferenced only by the `browser` tool's `urlHandle` and
   `valueHandle` on a browser host; there is no general value dereference,
   release, or garbage-collection contract. Raw operator reports may expose
   artifact paths and canonical references. Owner: `cf-harness`. Retirement:
   every model-facing path uses held opaque handles with explicit lifetime and
   release/readback semantics while operator tooling retains resolvable
   provenance.
5. **Durable trusted-host pattern execution.** Each `run_pattern` call creates a
   detached Fabric piece whose source revision remains a retention root. The
   piece stays out of the piece list until `assign_slug` names it; abort stops
   the created piece. There is no deadline, resource ceiling, deletion, or
   garbage collection. Fabric session CFC posture can refuse tainted strict
   writes, but resource lifecycle and registration settlement remain incomplete.
   Owner: `cf-harness` and Fabric runtime tooling. Retirement: callers can
   bound, enumerate, retain, and delete tool-created resources, and cancellation
   fully settles both registry membership and assigned names.
6. **Side effects gated on authority rather than on flow.** Every side-effecting
   tool except `run_pattern` — and `submit_result`, which has no effect outside
   the run's own record and is admitted by its configuration — is admitted by a
   check on its effect class and on whether the run carries a direct-command
   binding. The class is the descriptor's static one unless the tool classes
   each call (`effectClassOf`): `finish_task` is `side-effect` when it carries
   client actions and `read` otherwise, so an answer, question or give-up keeps
   the read path while actions need a direct-command binding. The decision is
   recorded before the tool runs, so it is not a commit point. One case consults
   a label: under `observe` and `enforce-explicit`, a `run_command` write whose
   catalog row declares a `write` or `change` effect and a `sink` is admitted
   without a direct command when the run's label is known and fits the sink's
   confidentiality (proposed in specs#131). The label is the model context's
   observations joined with the prompt confidentiality the host declares in the
   run manifest (`cfc.promptConfidentiality`); a run with no declared prompt
   label, or one whose model context holds an observation with an assumed label
   (an answer with no `ifc` and no declared reads, a row labeled only by its
   query, any output no observation labelled unless its tool's output is public
   by construction or labelled another way, or a child run or earlier turn that
   held one), is refused. The harness posts the label as `ifc` with the call,
   or, for a direct-command or `observe` write whose label is not whole, the
   confidentiality it knows with no integrity and `complete: false`, and the
   sink's host promises to check it against the real target, store it (joined
   with the target's declared label when it is not whole) and return it on later
   reads; the harness does not verify that promise. A command whose write grants
   lasting authority (CFC §7.1) declares an integrity floor on its sink, which
   keeps every such write behind a direct command. The agent runner
   (`runtime/agent-runner`) takes a job's prompt label as the request's
   `promptConfidentiality` and writes it into a run manifest beside the job's
   artifacts (source `agent-runner`, which leaves the job's model credentials as
   they are without a manifest). The label is the submitter's claim, which the
   harness cannot check. A job that declares none declares no prompt label, so
   under the `enforce-explicit` mode every runner job runs at, its sinked writes
   from a task that is not a direct command stay refused as unknown; a
   direct-command task's writes run and post their label marked incomplete. A
   conversation's label is fixed at its first job, and a message declaring
   another, or none where it declared one, is refused, as the harness refuses a
   resume under another label, a run recorded with no manifest included.
   `run_pattern` is the exception and shows the shape the rest want: a named
   sink, an explicit ceiling, and the runner's commit boundary deciding. Owner:
   `cf-harness` and the CFC runtime. Retirement: each side-effecting tool's
   effect is declared as a named sink whose ceiling the runner's boundary commit
   evaluates, so that a refusal comes back as structured evidence rather than as
   an allow recorded in advance.
7. **Direct-command bindings not bound to a subject or a submitted value.** Both
   minting surfaces produce a binding from constants: the console's is a
   module-level value reused for every turn of every session, and the CLI's
   carries a resume-run id or a workspace path in the `subject` field. Neither
   populates a `valueDigest`, and neither supplies the trusted input-capture
   record a non-render surface needs. The transport contract already types
   `subject`, `eventId`, `valueDigest`, `slotDigest`, `snapshotDigest`, and
   `targetPath`. A steer a host hands a running loop through `takeMessages`
   carries this deviation further: it joins the run under the run's binding, so
   a run bound this way gives each later message the authority it gives the
   first. The loop refuses `takeMessages` under a binding that does carry a
   digest. Owner: `cf-harness`. Retirement: each surface mints per submission,
   over the submitted value's digest and an authenticated subject, and a steer
   is a submission that mints its own.

<!-- Deviation identifiers match the design and audit references. -->

10. **Loom row labels assumed, not read.** A row a Loom retrieval tool returns
    with no `ifc` field is given the label of the query that produced it — the
    confidentiality of the tool call's input label, which is the run's
    accumulated model-context label — and that assumed label is what is measured
    against the run's ceiling, recorded as the observation, and available to
    stamp on a document when the result cites the row. The pinned loom emits no
    `ifc` on any retrieval payload, so this is the path every real row takes.
    The assumption can under-label a row: what it holds is decided by its store,
    not by who asked. A row whose `ifc` is present and unreadable is still
    refused, and loom's own facet filtering still runs first on the host. The
    rule is `labelForUnlabeledLoomRow()` in `src/tools/loom-retrieval.ts`, and a
    host command's answer, measured as one row, takes the same path unless it
    declares the reads it made: such an answer is labeled by its reads' own
    labels joined with its arguments', and only a command that has not declared
    yet still takes the assumed label; see
    [Read-only Loom retrieval](LOOM_RETRIEVAL.md) and
    [Host commands](LOOM_COMMANDS.md). Owner: `cf-harness` and loom. Retirement:
    loom returns a label per row and the function reads it, and every command a
    run may be granted declares its reads, so that an answer declaring none is
    refused.

## Test evidence

- `deno task test` — package contract suite.
- Handle-table, prompt-loop-handle, cross-agent-handle, `describe_handle`,
  schema-shape, image-attachment, compaction, provenance, provider/auth,
  `run_pattern`, agent-result-writer, Fabric-session-CFC, and local-Loom-host
  suites — model boundary, observation integrity, context continuity, request
  attribution, external side effects, and exact resume binding. The
  result-writer suite runs over an in-memory runtime at the fabric session's
  enforcement rung and reads every label it asserts back through the runtime's
  own label view.
- Loom `tests/harness/` and dispatch tests — capability skew, commands,
  cancellation, mounts, structured results, interactive translation, and run
  review.
