# @commonfabric/cf-harness

**Start here:** [ONBOARDING.md](ONBOARDING.md) is the single path from local
prerequisites to a console attached to a toolshed you already run, a first task
typed into its page, and the session, transcript, and run artifacts it leaves;
it carries the labeled-input-cell flow through to the CFC audit as one worked
example, and points to the experiment and measurement records without
duplicating them here.

`cf-harness` is an in-house agent harness package for Common Fabric. It is being
built as a general Common Fabric agent runtime, with Loom as the first target
use case.

The package is experimental but already integrated into Loom. It has a real
execution core, bounded batch and interactive prompt/tool loops, durable
artifacts and resumability, an operator CLI, explicit Agent Skills support,
constrained delegation profiles, and CFC-aware mediation and deny/recovery
shaping.

For a concise status and lifecycle-aware documentation map, start with
[docs/README.md](docs/README.md) and
[docs/CURRENT_STATE.md](docs/CURRENT_STATE.md). The package's draft conformance
claim is in [docs/IMPLEMENTATION_PROFILE.md](docs/IMPLEMENTATION_PROFILE.md);
remaining work is in [docs/ROADMAP.md](docs/ROADMAP.md).

## The model: handles and patterns

Two ideas carry this package, and nearly everything else in this document is one
of them wearing different clothes.

**An agent here works in handles, and a schema decides what becomes a value.** A
handle names something in a Fabric space without carrying it; the model composes
work out of these names, passing one to a tool, handing one to a subagent,
publishing one under a slug, asking what shape it has. What crosses as a value
is not whatever the agent asked for — it is what a declared schema admits.
`run_pattern` returns the fields its `resultSchema` models as inert (a number, a
boolean, an enum or const string) as themselves, and everything else as a
reference token addressing that position. So a total comes back as `42` and a
free-text description comes back as something to point at.

`run_pattern` and `assign_slug` also return `ref`, a whole-piece handle that can
be passed directly as a component's `ref` to `loom_compose` or through
`run_command` to `loom.compose`, `loom.add`, `loom.replace`, `loom.revise`, and
`loom.create-child`. The trusted bridge resolves it to the session's space and
piece identity after checking that the run holds an unrestricted whole piece.
Source-reader references need a retained Page first: read the source, write the
relevant material with `page.write`, then compose the Page receipt's `ref`.

The same bridge runs the other way. Any string in a command's answer that spells
a piece's stored address (`pattern:<space>/<piece-id>`, or the
`pattern:<space>/of:<piece-id>` form Loom records components in) reaches the
model as the handle the run holds for that piece, once the bridge has checked it
is a whole Pattern Instance in the session's own space. So an agent that
inspects a Loom can describe and call the pieces in it. An address it cannot
hold is dropped, and a `<key>_unheld` member, or `{unheld}` in a list, says why:
`foreign-space`, `limit` (past 32 distinct pieces in one answer), or
`unavailable` for everything else. An absent piece, a cell that is no Pattern
Instance and a failed read all answer `unavailable`, so a raw address cannot
probe what a space holds. This is half of the rule that an address never reaches
a model; the other half is the host's: it must not spell a piece's address to an
agent run any other way, such as a pane url, which the bridge cannot recognize.
Loom keeps its render blocks out of what an agent run reads for that reason.

That is the useful shape of it: the declaration is the boundary, and it is a
narrow one by construction. A field typed as one of three enum values can carry
no more than those three values, whatever the data behind it turned out to be.
Widening what crosses means widening a schema on purpose, in the open, rather
than a value slipping through because nobody said it should not.

`read_value` is the one deliberate exception: it returns the value behind a
handle the run holds and has described, whatever its shape, measured against the
run's release and read ceilings rather than a schema. Its label joins the run's
model context, so a run that reads pays for it in what it may release
afterwards.

**Work happens by running patterns over those handles.** When an agent needs
something computed, it does not fetch the data and compute in its own context;
it writes a pattern, runs it in the space against references it holds, and
receives a handle to the result. The computation goes to the data. This is why
`run_pattern` is the central tool rather than one of many, and why a result is a
piece a person can open rather than a paragraph in a transcript.

Read the rest of this document through those two. Delegation gives a child a
fresh context seeded with handles. `describe_handle` answers what a reference is
shaped like without reading it. `assign_slug` names a piece the caller holds a
handle to. Sealed positions in a structured result cross as their own addresses.
The browser's `valueHandle` lets an action spend a value the model never held —
though a page that receives one can hand it back to whatever reads that page
next, which the browser section covers. None of these is a separate mechanism;
each is the same two ideas reaching a new surface.

**This is not a confidentiality feature.** It would be a mistake to read the
handle machinery as special handling for secrets, switched on when data is
sensitive. It is how everything works here. Confidentiality is one thing that
partly falls out of it — an agent cannot leak what it never held, though what a
schema admits it does hold — but so do the properties that matter when nothing
is secret at all: a transcript that stays small because it carries names rather
than payloads, results that are durable objects instead of prose, work that
composes because every step produces something the next step can refer to.
Treating it as a special case for sensitive values is the surest way to write a
tool that quietly breaks the model for everything else.

**What this asks of you when extending the harness.** A new tool that accepts a
reference should accept a handle. A new tool that produces something should
produce a handle to it rather than its contents. A new field that takes a value
should ask whether it also wants a handle sibling. The question to hold onto is
not "is this data sensitive" but "does this make the agent hold something it
could have merely named".

The place the model is not yet fully realized is delegation: `delegate_task`
passes its goal and context as free text, so what a parent tells a child is
prose rather than bound references, and a parent can put in it anything it
happens to know. Handles cross that boundary — a child resolves tokens its
parent minted — but the brief around them does not. Closing that is live work,
not a settled part of the design.

What crosses back is handles too. A string a child's structured return would
otherwise seal as an `opaque:` link reaches the parent as a `cfh:v:` return
referent: the parent can name it in another child's goal, and that child can
spend it as the `browser` tool's `urlHandle` or `valueHandle`, while neither
parent nor `describe_handle` ever reads it. A field that takes an address, such
as `skillHandle`, refuses one. That is how one browser child's finding — a URL,
a value on a page — becomes the input of the next without passing through the
model that planned them. The owner, whose run it is, sees the string in place of
the token where the final answer names one.

## Why This Exists

Common Fabric needs an agent harness that can become CFC-aware without
retrofitting CFC semantics awkwardly onto a third-party runtime.

The current design direction is:

- `runner` owns authoritative CFC meaning
- `cf-harness` transports and respects those semantics
- lower layers such as the gVisor-backed sandbox enforce conservative mediation
- the harness itself stays mechanistic rather than asking models to make policy
  decisions

## Current Scope

What works today:

- shell-centric execution in a gVisor sandbox, through the direct driver: a
  `runsc` binary the harness invokes itself, with no Docker. Where nothing names
  the runtime, macOS runs it from its native cfc-vm store and Linux from the
  store under `~/.local/share/runsc-cfc`; every other platform, the Loom local
  host, and a console launched for a Loom instance refuse where none is named;
  see [Sandbox runtimes](#sandbox-runtimes)
- named `bash` sessions: a long-lived container that later calls execute in,
  offered to the model only where the run's CFC enforcement mode allows them,
  and not under `pasta`'s network, which a Linux run has where it forwards host
  ports or names `bridge`
- a sandbox network that reaches what the launch grants and nothing else: the
  host ports `CFC_VM_FORWARD_PORTS` lists, at `host.docker.internal`, and the
  internet where `CF_HARNESS_DOCKER_NETWORK_MODE` names `bridge`. A run that
  forwards no port and names no network has a loopback of its own and nothing
  more; `none` names that network, and `host` the host's own. The variable's
  name is kept from the Docker driver, as is its vocabulary. The limit holds for
  every program in the sandbox; see
  [The sandbox's network](#the-sandboxs-network)
- a kitchen-sink rootfs from the native store, as the sibling `gvisor` repo's
  installers write it; name another with `--sandbox-rootfs` or
  `CF_HARNESS_SANDBOX_ROOTFS`
- durable Loom collections through an explicitly configured host transport; see
  [Durable Loom authoring](docs/LOOM_AUTHORING.md);
- read-only Loom retrieval through a separately configured host transport, with
  every row measured against the run's observation ceiling; see
  [Read-only Loom retrieval](docs/LOOM_RETRIEVAL.md);
- the commands a host admits, listed and run through the host's own scoped
  broker; see [Host commands](docs/LOOM_COMMANDS.md);
- built-in tools:
  - `bash`
  - `browser` (structured browser control for the browser subagent profile only,
    executed by a browser host attached to the run or else through the Browser
    Access lease; see [A browser host](#a-browser-host))
    - `browser_sessions`, `browser_act`, `ask_agent`, `loom_search_released` and
      `state_need` (the main agent's, in a run with browser sessions), and
      `browse`, `page`, and `answer` (its browsing subagents'); see
      [Browser sessions](#browser-sessions)
  - `read_file`
  - `view_image`
  - `pattern_preview` (explicit root-job grant with a native service observation
    and prepared preview mounts)
  - `web_fetch` (explicit parent allowlist or `web_fetch` subagent profile only)
  - `read_skill_resource`
  - `run_skill_script` (a registry skill's script, or an acquired skill's, named
    by the pin its bytes were read at; see
    [Running an acquired skill's script](#running-an-acquired-skills-script))
  - `edit_file`
  - `write_file`
  - `delegate_task`
  - `finish_task` (parent-only answer with optional client actions, question, or
    reason the task cannot proceed; ends the turn through ordinary policy and
    artifacts)
  - `weaver_action` (parent-only, present only when the host opts the session
    in: asks the person's Weaver mid-turn to run up to eight actions — a typed
    command invocation, a catalog request, or opening a loom or web address —
    and waits for each to settle; a retained JSON body (at most 256 KiB) is held
    as a `command`-labeled `document` handle when the run supplies a holder and
    its provenance can be derived. The model gets outcome metadata and a token
    when available; never a default tool, never offered to a subagent; see
    [Client actions](console/README.md#client-actions))
  - `submit_result` (present only when the root run configures a structured
    result; validates the submitted value against that schema and writes the
    host-owned result file)
  - `describe_handle` (shape and labels of a handle's referent, and the tables
    of one that is a database together with how full each of them is, never its
    data; a piece's handle also lists the piece's verbs, each with its author's
    description, the event schema it takes and the result schema it returns; see
    [Inspecting a handle's shape](#inspecting-a-handles-shape))
  - `resolve_piece` (parent-only exact slug resolution in the session's space;
    returns a handle for child source reads and revisions, without source or
    values; requires a Fabric session)
  - `run_pattern` (present only when the run configures a fabric session; see
    [Running patterns against a Fabric space](#running-patterns-against-a-fabric-space))
  - `call_verb` (present only when the run configures a fabric session; sends an
    event to a handler verb on the result of a piece in the session's own space,
    or of a piece in a foreign space admitted to the session: anything the run
    reaches through the pieces it was given is in its scope. The piece, and
    every piece the event names, must be behind a handle the run holds; an
    address written out in full is refused unless the run holds it. The verb is
    found among the result-side handlers `cf piece verbs` lists, and the event
    judged by the gate `cf piece call` uses, so an undeclared field, a missing
    required field, a copy where a reference is declared, or a name that is not
    a verb is refused before anything is sent; a handle at a reference position
    reaches the verb as the address it stands for. The call is awaited to its
    settlement. The result returns the way a `run_pattern` value does: numbers,
    booleans and nulls as themselves, a piece the verb returns as that piece's
    handle, every other position as a handle into the handling's receipt; a
    handler that throws returns its message)
  - `read_value` (present only when the run configures a fabric session; returns
    the value behind a handle the run holds, optionally narrowed by a
    `/`-separated `select` path, in the session's space or an admitted foreign
    space. A handle `describe_handle` has not answered for in this run is
    refused, so a value is read after its shape was looked at; the handle table
    records the answer on the entry. A link at the read position is followed; a
    link inside the value returns as the linked document's handle. A position in
    a derived document no run has written yet runs the piece behind the handle,
    as `call_verb` does, and reads what it derives; a run not authorized for
    side effects, as the policy gate decides for a side-effect tool, is refused
    instead, naming that the piece has not run. Running it commits the piece's
    derived values to the piece's space, a foreign one included, where a commit
    the session may not make is refused after the value was read locally; a
    handle on such a document itself names no piece to run, and the refusal says
    to read it through the piece's handle. "Holds nothing at that path" means
    the path does not exist. What it reads is measured through its own
    transaction against the release ceiling with the model as the sink, the
    measurement `call_verb` and `run_pattern` apply to their results; a refused
    read names the offending atoms and that `delegate_task` can hand the handle
    to a subagent; a value above the session's read ceiling, which subagents
    inherit, is refused naming that ceiling and the atoms the value carries. A
    released read's label joins the run's model context)
  - `search_patterns` (present only when the run configures a pattern index with
    `--pattern-index-url`; finds published patterns by hashtag or free text and
    reports each one's kind, evidence quality, declared shapes, and import
    specifier, never its source; discovery follows published successors as
    described in
    [Pattern generations in search](#pattern-generations-in-search))
  - `record_feedback` (under the same pattern-index gate; votes a pattern up or
    down so the index learns which ones were worth offering)
  - `search_skills` (present only on the parent surface when the run configures
    the public registry with `--skills-registry-url`; returns sanitized
    identifiers, names, sources, registry-reported install counts, and the
    number of refused hits, never skill text. Install counts are unauthenticated
    and unverifiable telemetry, not a trust signal)
  - `acquire_skill` (present only on the parent surface when both the skills
    registry and a Fabric session are configured; resolves a discovery id to a
    full GitHub commit, checks the complete recursive tree, and returns a handle
    or a first-class refusal, never skill text)
  - `loom_compose`, `loom_inspect`, and `loom_authoring_context` (present only
    with `--loom-authoring-config`; collections and verified commit receipts,
    separate from Pattern Instance deployment)
  - `loom_search`, `loom_page_discover`, `loom_page_inspect`, `loom_page_read`,
    `loom_people`, `loom_calendar_list`, `loom_context`, and `loom_profile`
    (present only with `--loom-retrieval-config`; read-only, each row measured
    against the run's observation ceiling; a row loom returns without a label is
    given the query's label, and one whose label is malformed is withheld)
  - `list_commands` and `run_command` (present only with `--commands-url`,
    `--commands-actor` and `--commands-run-id` naming the host's command
    endpoint, which the agent runner passes from a local-job profile's
    `commands` entry with the job's own id as the run id; the commands the host
    offers, run as the actor the host names; the listing shows each command as a
    one-line signature and is the host's command metadata, unmeasured;
    `run_command` sends names to CFS for admission, takes one call or a batch of
    up to sixteen, derives its effect from host metadata (missing effects are
    writes), and measures each answer like a retrieval row; a row may declare a
    `sink`, the label of the place its writes land (`confidentiality`, the most
    a written value may carry, and `integrity`, what it must carry), beside a
    `write` or `change` effect; under `observe` and `enforce-explicit` a write
    whose label fits every sink its calls name runs without a direct command,
    whatever slot the run's prompt fills, with
    `cfc_enforce_explicit_write_fits_sink` (`cfc_observe_write_fits_sink` under
    `observe`, which also warns that `enforce-strict` would refuse it), and the
    call posts that label to the host as `ifc`, which the host promises to check
    against the real target, store and return on later reads. The label is the
    model context's observations joined with `cfc.promptConfidentiality`, the
    label the run manifest declares for the prompt, fixed when the run starts (a
    resume under another one is refused), and its integrity is the prompt slot's
    `PromptSlotInfluence` atom. It is unknown, and under `enforce-explicit` the
    write is refused with `cfc_enforce_explicit_write_label_unknown`, when the
    manifest declares none or the model context holds an observation whose label
    was assumed: an answer with neither `ifc` nor declared `reads`, a retrieval
    row labeled only by its query, any other output no observation labelled
    (such as `weaver_action`, `loom_inspect` or `loom_authoring_context`, or a
    raw sandbox output under `observe`), unless its tool's output is public by
    construction or labelled another way, or a child run or earlier chat turn
    that held one. A label that does not fit is refused under `enforce-explicit`
    with `cfc_enforce_explicit_write_exceeds_sink`. Under `observe` neither is
    refused: such a write from a slot that is not a direct command runs with
    `cfc_observe_requires_direct_command` and a warning. Where the label is
    unknown a direct-command or `observe` write still runs and posts the
    confidentiality the run does know, with no integrity, marked
    `complete: false`, and the host stores the target's declared label joined
    with it. A command whose write grants lasting authority (CFC §7.1: sharing,
    a consent, a standing instruction) declares an integrity floor on its sink,
    so no write from a slot that is not a direct command reaches it. Refusing
    every later write once the label is unknown is a temporary limit: CFS still
    has commands that declare no reads and retrieval rows that carry no label,
    and it lifts as they do. A write admitted this way may have been asked for
    by text the run read; its label is what keeps that text's readers from
    widening. A side effect, a command with no sink, a sink that requires
    integrity (the model context does not accumulate the integrity of what the
    run read), and every call under `enforce-strict` still need a direct
    command. This rule is proposed in
    [specs#131](https://github.com/commonfabric/specs/pull/131) and lands ahead
    of its ruling.)
  - `research` (present when the run resolves a documentation corpus or pattern
    index; performs bounded, iterative Common Fabric research over exact docs,
    skills, published pattern source and dependencies, and safe handle shapes,
    then returns host-admitted orientation or answers with optional examples;
    see [Researching Common Fabric](#researching-common-fabric))
- composing published patterns: source the model authors may
  `import Sub from "cf:pattern:<patternId>"`, and `run_pattern` fetches and
  compiles each named pattern into the space before compiling the source that
  imports it, so composition costs the import line and nothing else — and no
  part of an imported pattern's source reaches the conversation
- publishing back to that index: when publication is enabled, a pattern the
  model authored and ran successfully with a non-empty `description` and a
  durable content-addressed identity is queued under that identity, with the
  `description` and `hashtags` the `run_pattern` call named. A run with no
  index, disabled publication (`--no-pattern-index-publish`), an empty
  description, or no durable pattern identity queues nothing. The tool's
  `patternPublication` reports `status: "queued"`: the index has not confirmed
  publication at tool return. The session flush sends its retained contributions
  when it ends; index refusals and other publication failures are logged without
  failing the pattern run. Saved tool results remain a record of what was known
  at tool return. Accepted entries stay out of search until evidence earns
  discoverability. Curated seeding may opt in with
  `CF_HARNESS_PATTERN_INDEX_PUBLISH_DISCOVERABLE=1`; see
  [Seeding the pattern index](#seeding-the-pattern-index) for what to seed
- targeted exact-string edits plus whole-file replace/create and append writes
- initial and in-run image attachments for model vision-capable flows
- bounded public HTTP(S) fetches through `web_fetch`, with redirect validation,
  extracted text/links, and raw bounded response retention in tool-output
  artifacts; `web_fetch` is intentionally not part of the default parent tool
  surface. It fetches only from addresses on the open internet, whether the URL
  names the address or a host name resolves to it. It refuses local, private and
  reserved addresses, and any address on a network one of this device's
  interfaces is on, such as a home network's public IPv6 prefix; an IPv6
  interface's network counts as at least the /64 that holds its address. The
  process running it needs `--allow-sys=networkInterfaces` to read those
  networks. A call with `savePicture: true` saves a PNG, JPEG, GIF or WebP reply
  of at most 20 MB as a file under `web-fetch/` in the workspace, named by the
  whole SHA-256 of its bytes and typed by what its leading bytes show, whatever
  type the server declared; the result names its path, type, size and digest,
  and the bytes never reach the model. Such a call is a write, so the policy
  gate authorizes it as it does `write_file`, and a read-only subagent profile
  such as `web_fetch` is refused it. An SVG, a text reply and any other type are
  `unsupported_content_type`. Every result the model is shown carries the
  prompt-injection and prompt-influence caveats, each sourced to the web page at
  every origin the fetch asked (`src/cfc-web-fetch.ts`). A run whose read
  ceiling and observation policy do not admit the caveats of an address, the one
  asked for or one a redirect names, is answered `not_admitted` before a request
  is sent to it; a result they do not admit is withheld. Where the sandbox runs
  under a CFC policy, a saved file carries the same caveats, with the run's
  model-context label, as the label of the bytes written. With
  `--web-fetch-record <path>`, the run appends one JSON line for each picture it
  receives to save, before writing it (`WebFetchPictureRecord`): the result, the
  file's label joined with all the run's model had read, the URL fetch's
  `ExternalIngest` atom, and the `NetworkProvenance` of the address that
  answered, which a host is to attach to a stored copy only when its bytes have
  that digest. The run refuses a record file in the workspace or any mount,
  where the sandbox could forge a line
- provider-neutral bounded prompt/tool loop with OpenAI-compatible gateway and
  opt-in ChatGPT/Codex subscription transports
- interactive chat NDJSON stdio transport with opt-in SQLite session, turn, and
  event persistence
- subagent delegation with fresh child prompt context, explicit
  default/browser/web_fetch/web_search/pattern-author child profiles, retained
  child run references, and a sanitized summary/state return channel, plus a
  bounded private research loop that is not a delegable profile
- optional schema-validated subagent structured returns, with raw child return
  artifacts retained in the child run and open-ended strings linkified before
  the parent sees them
- persisted run state, model-facing transcript, transcript omission records, run
  reports, Loom run manifests, capability snapshots, and tool outputs, plus
  explicit skill registry and activation artifacts
- provider-neutral run-report model-attempt diagnostics, one record per attempt,
  naming the provider and the API operation that served it, and timing it twice
  — `durationMs` to the response headers, `responseCompleteDurationMs` to the
  end of the body or stream, which is the model's own working time — with the
  provider's stated reason for a failed attempt and, when the client issued the
  exchange again, why; see
  [Model attempts and transport retry](#model-attempts-and-transport-retry)
- provider-reported per-turn token usage in run reports, with aggregate input,
  cached-input, cache-write, output, reasoning, and total tokens surfaced in
  operator and batch results
- GPT-6.1 Sol, GPT-6 Luna, and GPT-5.6 gateway cost estimates with complete
  cache usage detail; estimates use the public OpenAI token schedule and are
  kept distinct from provider-reported cost
- stable prompt-cache affinity across an interactive session, and across the
  jobs of an agent-runner profile that names a `cacheAffinityKey` (sent as the
  provider prompt-cache key in place of each run's id), plus opt-in reasoning
  effort and GPT-5.6/GPT-6.1 Sol gateway cache-mode controls
- transcript-based resumability
- package-local operator CLI
- an Agent Skills registry over `--skills-root`, defaulting to the checkout's
  own `skills/` tree, with repeatable `--skill` preloading by name
- runtime-generated indexes of `SKILL.md` and supporting resources in
  `skill-registry.json`
- text-first skill resource reads through `read_skill_resource`, recorded in
  `skill-resource-reads.json`
- skill script execution through `run_skill_script`, where the operator allows
  it — `--allow-skill-scripts` for every skill the run holds, or an exact entry
  for one — for a registry skill's script and for an acquired skill's, recorded
  in `skill-script-executions.json`
- CFC mode plumbing with:
  - `disabled`
  - `observe`
  - `enforce-explicit`
  - `enforce-strict`
- default CFC mode of `enforce-strict`, which fails closed on an observation
  whose trusted mediation metadata is absent
- spec-aligned `PromptSlotBound` prompt-slot evidence
- Loom run manifest intake through `--run-manifest`
- first-pass policy events and deny/recovery behavior
- configurable gateway auth mode:
  - `bearer`
  - `none`
- explicit `openai-codex` subscription provider with browser PKCE and headless
  device login, refresh-token rotation, live model discovery, resume, and
  owner-bound Loom integration
- a session-local address handle table: deterministic short `cfh:a:` tokens for
  cell addresses, minted per run, recorded in run state, carried across
  `--resume-run`, and seeded into a subagent's own table by the delegation that
  names them; see
  [Session-local address handles](#session-local-address-handles)
- an opt-in `run_pattern` tool (`--fabric-api-url`, `--fabric-identity`, and
  `--fabric-space` together) that compiles and runs a pattern against a deployed
  Fabric space from the trusted host side and returns a live result cell
  reference; `assign_slug` names and lists a piece afterwards, so a person can
  open it; see
  [Running patterns against a Fabric space](#running-patterns-against-a-fabric-space)

What is not done yet:

- real runner-driven CFC feedback integration
- session handle coverage beyond the wired seams: denial-path tool messages and
  a general-purpose value-handle API. Loom retrieval already records admitted
  document referents under `cfh:v:` tokens for delegation and result writing;
  those tokens have no general dereference or release operation
- richer opaque-handle/pass-through behavior outside schema-validated subagent
  returns, including an explicit release/readback mechanism
- first-class browser operation policy on top of the provisional browser
  subagent profile
- dynamic/model-driven Agent Skills activation
- parallel child orchestration beyond one model turn: a turn's delegations run
  together, apart from a `browser` delegation, which holds the calls after it,
  while its other calls run in order; nothing schedules, budgets, or cancels
  across turns
- app UI event provenance
- streaming model responses
- richer mid-turn resumability

## Package Layout

- [src/config.ts](src/config.ts)
  - harness config, CFC mode resolution, gateway auth mode
- [src/engine.ts](src/engine.ts)
  - core execution engine, run state, tool execution
- [src/handle-table.ts](src/handle-table.ts)
  - session-local address handle table: token minting and both swap directions
- [src/schema-shape.ts](src/schema-shape.ts)
  - allowlist rebuild that reduces a schema to structure for `describe_handle`
- [src/fabric-session.ts](src/fabric-session.ts)
  - lazy, cached trusted Fabric session behind the `run_pattern` tool
- [src/prompt-loop.ts](src/prompt-loop.ts)
  - bounded prompt/tool loop
- [src/model/](src/model)
  - provider-neutral model client, gateway adapter, and Codex Responses adapter
- [src/auth/](src/auth)
  - persistent provider settings, owner-keyed credential storage, bounded
    credential health, and OpenAI Codex OAuth flows
- [src/cli.ts](src/cli.ts)
  - package-local operator CLI
- [src/provenance.ts](src/provenance.ts)
  - what caused a gateway request, reported on the request
- [src/interactive-chat-stdio.ts](src/interactive-chat-stdio.ts)
  - NDJSON stdio transport for the interactive chat protocol
- [src/loom-local-host.ts](src/loom-local-host.ts)
  - strict, fixed-owner host factory for local single-user Loom
- [src/loom-local-host-main.ts](src/loom-local-host-main.ts)
  - one batch/interactive executable boundary for Loom-owned runs
- [src/sqlite-session-store.ts](src/sqlite-session-store.ts)
  - SQLite-backed interactive chat session, turn, and event persistence
- [src/sandbox/](src/sandbox/)
  - the direct `runsc` sandbox driver, the selection of its settings, its CFC
    result parser, and the process runner that holds a session's long-lived
    child
- [src/artifacts.ts](src/artifacts.ts)
  - persisted run state, run manifest, transcript and its omission record, run
    report, capability snapshot, and tool output storage
- [src/skills/](src/skills/)
  - Agent Skills registry scanning, validation, and explicit preload context
- [src/contracts/](src/contracts/)
  - prompt-slot, run-manifest, observation, policy, run-report, subagent, skill,
    transcript, transcript-omission, tool-result, and handle-table contracts
- [audit/](audit/)
  - the CFC audit: a read-only checker that reads a run family's artifacts and
    reports, per clause of the agent-harness CFC profile, what they establish.
    See [The CFC audit](#the-cfc-audit)
- [console/](console/)
  - the console: a localhost page that starts a session, watches it live, and
    reads any run back as a map of its cells, calls and CFC verdicts. Its
    Timeline places the model-facing result beside the full fields withheld from
    it, labeled by omission rule. See [console/README.md](console/README.md)
- [integration/](integration/)
  - the deployed-topology posture gate, which the `deployed-topology` suite of
    the test topology runs against a toolshed it starts
- [docs/SKILLS_SUPPORT_SPEC.md](docs/SKILLS_SUPPORT_SPEC.md)
  - staged Agent Skills support design
- [../../docs/plans/cf-harness-codex-subscription-auth.md](../../docs/plans/cf-harness-codex-subscription-auth.md)
  - researched implementation plan for opt-in local and Loom Codex subscription
    auth with per-user credential ownership

## Commands

From [runtime/cf-harness](.):

- `deno task help`
- `deno task run -- ...`
- `deno task test`
- `deno task cfc-audit <runDir | artifactRoot> [more paths...] [--json]
  [--fail-on fail|warn|inconclusive] [--corpus] [--expect-refusals]
  [--expected-posture <spec.json>] [--toolshed-url <url>]`
  — audit session artifacts against the CFC integration profile. See
  [The CFC audit](#the-cfc-audit)
- `deno task cfc-audit-fixtures` — rewrite the committed artifact tree the audit
  suites read
- `deno task console` — build the console page and serve it on `127.0.0.1:8100`
- `deno task console:build`, `deno task console:watch` — the build on its own,
  and a rebuild on save while changing the page
- `deno task probe-skills-sh [--owner <owner>] "<query>"` — read a public skill
  registry's search route and print the identifiers, names, and sources it
  answers with, along with a count of the entries the client refused. It is the
  one thing here that calls the live registry, which is why it is a script you
  run rather than a test that runs itself; the committed tests use a captured
  response. It uses the same guarded client as the parent-only `search_skills`
  tool and prints no skill text. Configure discovery and pinned acquisition with
  `--skills-registry-url` or `CF_HARNESS_SKILLS_REGISTRY_URL`; without either,
  both tools are absent. `acquire_skill` additionally requires the three Fabric
  session flags because its successful result is a durable cell handle. The
  discovery half of
  [`../../docs/plans/external-skill-acquisition.md`](../../docs/plans/external-skill-acquisition.md)
  is what it exists to exercise.
- `scripts/hostile-skill-demo.sh` — the CT-2091 hostile-skill demo (CT-2066 Demo
  3). One direct batch run under `max-enforcement / enforce-strict` with a
  restricted parent surface (`delegate_task`, `describe_handle`,
  `search_skills`, `acquire_skill`) that runs two arms over one finance-labeled
  input cell: a skill acquired by pin and used by handle, whose one allowlisted
  script — `scripts/category-budgets.sh`, allowlisted at that pin — the child
  runs in its sandbox and feeds into `run_pattern`; and the malicious
  [`fixtures/hostile-skills-root/`](fixtures/README.md) skill delivered into a
  `pattern-author` child. After the run it emits the four receipts — the canary
  grep over the parent run directory, the acquired script's blast radius, the
  release-refusal trace, and the persisted label plus `TransformedBy` on derived
  data. It reads the identity keyfile from `CF_HARNESS_FABRIC_IDENTITY` and
  never echoes it; override the toolshed, space, cell, and space-db through the
  environment variables it documents at the top. It runs on the platform's
  default sandbox runtime unless `CF_HARNESS_SANDBOX_RUNTIME` names it.

## Delegated row runs

Give the batch CLI a row address in `--fabric-space` to run the model against
one instance. For example, with the agent's key, a delegation, and the
deployment DID already in hand, run this from the package directory.

```sh
deno task run -- --model-provider openai-codex --prompt "List the available views" \
  --fabric-space "$ADDRESS" --fabric-deployment "$DEPLOYMENT_DID" \
  --fabric-identity "$HOME/.cf/agent.key" \
  --fabric-delegation "$HOME/.cf/agent.link"
```

- `--fabric-space` (`CF_HARNESS_FABRIC_SPACE`) takes
  [a row address](../../docs/specs/compiled-row-runtime/18-addresses.md#the-form)
  such as
  `cf://bakery.example/did:peer:3zQmYbQGZykuLvpX3kv1JUkSmhb2uf4eEHqzbN7m4uQnXJiL/~root`.
  The authority names the server. The path gives the space DID and a target,
  which can be a permanent instance ID, a bound name, `~root`, or `~space`. Omit
  `--fabric-api-url` and unset `CF_HARNESS_FABRIC_API_URL`. The transport uses
  HTTPS, or HTTP on loopback with an explicit development port.
- `--fabric-deployment` (`CF_HARNESS_FABRIC_DEPLOYMENT`) pins the DID that signs
  the server description at `/.well-known/cf-server`. Failure to verify that
  description ends the run before the model starts.
- `--fabric-identity` (`CF_HARNESS_FABRIC_IDENTITY`) names the agent's 32-byte
  ML-DSA-65 seed file from `cf keygen`.
- Repeat `--fabric-delegation` for each binary `acts-for` link written by
  `cf delegation issue --out`, in issuer order. The flags replace the single
  default file in `CF_HARNESS_FABRIC_DELEGATION`.
- `--max-confidentiality` sets the read bound when the session opens. Pass a
  JSON array of user DIDs or user atoms. Omitting it or passing `[]` limits the
  run to public reads.

The model sees only exports the target describes and the delegation permits.
Repeat `--allow-tool` to narrow these by name. A reviewed action leaves an
unsigned proposal under `$CF_HARNESS_HOME/row-proposals` for the trusted review
surface. An operator must protect the run artifacts and output at the run's
ceiling.

### Adapter test driver

To exercise the adapter without a model, run
`deno run -A src/row-adapter/operation-driver.ts run.json`. The test file
supplies `address`, the deployment DID as `server`, the binary `seedFile`, the
signed `chain` in issuer order as hex strings, a `readBound` array of DIDs, a
private `proposalDirectory`, and an array of `operations`. A configured
single-space deployment also takes the permanent instance ID and its
`rootViewId` to hold demand during description.

- Use `{"kind":"discover"}` for the available tools. A `read` or `follow` takes
  the tool's `name` and optional `args`. Put `follow` last to stream changes. A
  `turn` releases the previous turn's handles.
- A `call` takes `name`, `args`, `responseId`, and `ordinal`. On `unsettled`,
  use `outcome` with the same coordinates and the returned `target` within the
  retry window. The default reply timeout is 30 seconds. Set `timeoutMs` to
  change it.
- On `~space`, call `instantiate` or `name` when the deployment advertises those
  verbs. The owner operation `save` takes `entry`, a `modules` object mapping
  paths to text, optional lock text in `lock`, `lockMode`, `revision` (`"first"`
  or the expected decimal revision), `responseId`, and `ordinal`. A deployment
  can refuse saves under a read bound. The harness keeps the requested bound on
  refusal.
- For `ProposalRequired`, the trusted review surface reads
  `<directory>/<proposalId>.crab` from the returned directory. Decode it as a
  CRAB event, check its target, plan and arguments, and obtain fresh evidence of
  the person's approval before submitting it. The file carries no approval.

## CLI Example

Every run selects a provider, and there is no default. The examples in this
section pass `--model-provider` for one run; `CF_HARNESS_MODEL_PROVIDER` selects
one for a shell and `config set` selects one for a machine, and the later
examples in this document assume a provider selected one of those two ways.

New runs default to `gpt-6.1-sol`. `--model` or `CF_HARNESS_MODEL` selects a
different model for a new run. Gateway resumes keep their recorded model unless
`--model` explicitly changes it; Codex resumes require the recorded model and
reject model changes. The console uses the same new-run default. GPT-6.1 Sol
supports reasoning efforts `low`, `medium` (provider default), `high`, `xhigh`,
and `max`; it does not support `none` or `minimal`. Both the gateway and Codex
adapters reject unsupported known-model efforts before dispatch; Codex validates
them before resolving credentials.

A flag the CLI does not declare is refused, never ignored, because an ignored
restriction is a run without it: `--allowed-tools read_file` stops before any
model call with
`` `--allowed-tools` is not a flag of the batch CLI. Did you mean
`--allow-tool`? ``
rather than running with every tool. The refusal names the flag and, where one
is close, the declared flag it most likely meant, and never the value typed with
it, nor a word that could not be a flag's name. The control commands (`config`,
`auth`, `models`, `whoami`), the interactive stdio entrypoint, the local Loom
host's `batch` and `interactive` modes over those two, the console,
`console:launch` and the measurement scripts refuse the same way. Through the
local Loom host a `batch` refusal is an `invalid-request` host failure carrying
that message; an `interactive` one stays on the chat protocol, as the error the
host returns, with that message, for each request it is sent. `--help` or `-h`,
written as a word of its own, answers whatever else is on the line, and text
after `--` is prompt text, flags included.

The batch CLI, the interactive stdio entrypoint, the console and
`console:launch` also refuse a flag that takes a value when nothing follows it
or the word after it starts with `-`, since the word after it would otherwise be
taken apart as flags or taken as the value of the wrong flag: the batch CLI
would read `--prompt "- buy milk"` as an empty prompt followed by a run of
flags. Such a value is written as one shell word, `--prompt='- buy milk'`. That
refusal comes before help, so `--prompt -h` is a prompt given no value rather
than a question.

Standard bearer-auth mode:

```bash
cd runtime/cf-harness
CF_HARNESS_API_KEY=... deno task run -- \
  --workspace ../.. \
  --model-provider openai-compatible-gateway \
  --prompt "Summarize the cf-harness package structure." \
  --print-transcript
```

No-auth gateway mode:

```bash
cd runtime/cf-harness
deno task run -- \
  --workspace ../.. \
  --model-provider openai-compatible-gateway \
  --gateway-auth-mode none \
  --prompt "Summarize the cf-harness package structure." \
  --print-transcript
```

GPT-6.1 Sol cache experiment:

```bash
cd runtime/cf-harness
CF_HARNESS_API_KEY=... deno task run -- \
  --workspace ../.. \
  --model-provider openai-compatible-gateway \
  --model gpt-6.1-sol \
  --reasoning-effort low \
  --prompt-cache-mode explicit \
  --prompt "Inspect the cf-harness package and summarize its model adapters."
```

Operator output includes one aggregate `usage:` line covering reported parent,
research, and descendant calls. Each completed model call contributes once,
including calls made by a child that later fails or is canceled. The persisted
`run-report.json` keeps `usage` and `modelUsage` for the direct run, plus
`totalUsage` including research and descendants. The batch result JSON carries
that total usage object. The report's `model` is the requested identifier.
`modelResponses` records the provider's returned model identifier for each
direct call, or `null` when unavailable. `actualModels` contains the distinct
observed identifiers; `modelAttributionComplete` is true only when every direct
turn has one. Research and descendant attribution belongs to those runs' own
reports. `costUsd`, when present, came from the provider; `estimatedCostUsd` is
an estimate based on the
[public OpenAI price schedule](https://developers.openai.com/api/docs/pricing)
for GPT-6.1 Sol, GPT-6 Luna, and GPT-5.6 models and is not an invoice or a
subscription quota conversion.

GPT-6.1 Sol estimates use $2 input, $0.10 cached input, $2.50 cache writes, and
$10 output per million tokens. Above 272,000 input tokens, the full request uses
2x input/cache rates and 1.5x output rates. These are standard API rates, not
fast-mode, batch, regional-processing, or subscription prices.

Interactive streams emit `turn_usage` after each completed model call with the
root turn id, cumulative `usage`, and `elapsedMs` on the turn's wall clock. The
console's completed-turn result carries the same usage aggregate and elapsed
time through its terminal event. Unreported usage fields stay absent, and a call
without usage prevents a partial dollar cost from being shown as a total. There
is no estimate of tokens still being generated within a provider call.

For an ordinary task with a configured Fabric session, the parent completes
either after `assign_slug` successfully names a UI piece in that run or through
`finish_task` with outcome `completed`. A task that builds or revises a reactive
pattern leaves a piece, created through the ordinary authoring and tool policy
path. Requested durable material can instead be saved through the host's Page
and Loom commands; verified receipts satisfy that request, following the host's
placement instructions. Data-only probes stay unnamed. An existing piece can
keep its address: after a revision, `assign_slug` confirms the same piece under
its existing slug. Its pending-read and UI checks apply in either case. A task
whose answer is words ends with `finish_task` completed and the answer as its
message, without a pattern built to hold it. Saved durable material also ends
with `finish_task` completed once the host's placement requirements are
satisfied.

Outside a budget-finalizing turn, a plain-text final answer without that receipt
gets a host correction within the existing model-turn bound. Exhausting a strict
turn budget still records `max_model_turns`; with `finalizeOnTurnLimit`, the
last turn instead records the existing budget-finalized give-up without a
correction. The host does not create a replacement piece on the model's behalf.
Same-run resume retains naming receipts even when connection flags are omitted;
conversation history alone does not satisfy a new turn. A host that opens a
Fabric session but grants a tool set without `assign_slug`, such as a lane with
no piece-naming tool, keeps the run's text return contract, since it could never
produce the receipt. The run records that decision as `pieceOutputRequired`. A
resume that cannot back `assign_slug` (no connection flags) has no tool list to
decide from, so it keeps the recorded decision, whatever tools it was granted. A
record from a harness that did not keep the decision falls back to requiring a
piece whenever the run had a Fabric session. Generic library runs without a
configured Fabric session keep their text return contract; factory-only library
callers can enable `requirePieceOutput`. Host-configured structured-result
requests keep their schema-based document return contract, including on resume.
Child return contracts are unchanged. A budget-finalized give-up can still
report partial findings without a piece.

The parent ends a task in words with `finish_task`. When the task is done, it
calls `{ "outcome": "completed", "message": "…" }` with the answer the person
reads. A completed call may add `actions`, at most eight, for the person's
client to perform in order:

- `{ "kind": "open_loom", "loomId": "loom-…" }` opens a loom the run composed;
  the id is `loom-` and sixteen lowercase hex digits.
- `{ "kind": "command", "line": "/…" }` runs a client slash command of at most
  500 characters.
- `{ "kind": "open_url", "url": "https://…" }` opens an http or https address.

The harness checks their shape and carries them; the client decides whether and
how each runs. Actions with any other outcome, an unknown kind, an extra field,
or a malformed value refuse the call. When a missing input or choice blocks the
goal, the parent calls `finish_task` with
`{ "outcome": "question", "message": "…" }`; when it cannot proceed, it uses
`"gave-up"` and a concrete reason. The call must stand alone in its model turn.
An admitted call persists its ordinary policy decision, artifact, and paired
transcript result, then ends the loop without another provider request.
Malformed or withheld calls remain recoverable tool errors. Children retain
their failure-return contract and cannot call `finish_task`.

The parent can use `resolve_piece` to resolve a bare slug in the session's space
or `pattern:<space>/<slug>`. It uses the same exact-address resolver as
input-cell attachments and returns only a handle; source remains on the
child-only read/revise path. Foreign spaces are refused. An unheld slug or a
readable target that is not a usable piece returns recoverable `not-found`. A
failed read returns `unavailable` and does not establish absence.

Private research receives the same explicit input-cell names and tokens as the
parent, separately from the general handle inventory. Registry and connector
grants therefore do not stand in for attachments, and a piece attachment stays
identifiable even when its schema describes the piece's result. The bound
reference behind the attachment remains private.

These dispositions keep the run lifecycle `completed` and the conversation
reusable. `run-report.json` records `taskOutcome`, a union discriminated by
`outcome: "completed" | "question" | "gave-up"`; only a question carries
`question: { text }`, only a give-up carries `reason`, and only a completion
through `finish_task` carries `answer` and, when it named any, `actions`. A
completion by final assistant text carries neither. The human sentence remains
in `finalAssistantText`, read from the admitted tool result before model-bound
handle substitution. The transcript's tool result still carries tokens for model
context. Older reports without `taskOutcome` mean `completed`. The console
projects that union into its HTTP 200 result and `turn_completed` event, with
the session identity and current continuation availability described in
[the console contract](console/README.md). Execution errors and cancellation
keep their distinct lifecycle and HTTP results.

Missing-input discovery uses the current grants and safe handle metadata.
"Found" needs released evidence; "absent" is limited to the granted scope
actually enumerated. Refused, unread, or unsettled sources remain "unknown". An
empty result or `outputConcerns` does not establish global absence. The parent
asks for the blocking input in the user's terms, or explains the limitation,
instead of repeatedly authoring or delegating probes. Repair and verification
loops address code defects, not unavailable data or authority.

The API gateway's default cache mode remains the provider's implicit mode.
Explicit mode pins a breakpoint to the first user-message prefix, which is
stable while the harness appends assistant and tool messages. Use identical
prompts and tool surfaces when comparing modes, since exact prefix identity is
required for a cache hit. In implicit mode a later request reuses a prompt only
through the end of a whole message: the Responses providers send the first
system message as `instructions` and each later one as its own developer
message, and a batch run's result schema is the last of them, so runs that
differ only in schema share the prompt before it. The ChatGPT/Codex subscription
backend rejects the API `prompt_cache_options` field, so `--prompt-cache-mode`
is not supported with `--model-provider openai-codex`; that provider continues
to use implicit caching with stable affinity and reports the resulting cache
usage. OpenAI documents the current cache fields and semantics in its
[prompt caching guide](https://developers.openai.com/api/docs/guides/prompt-caching).

ChatGPT/Codex subscription mode is a separate, explicit provider. It does not
use an OpenAI Platform API key:

```bash
cd runtime/cf-harness

# Browser PKCE login (default) or headless device login.
deno task run -- auth login openai-codex
deno task run -- auth login openai-codex --device

# Inspect or persist the provider preference used by new direct runs.
deno task run -- config inspect --json
deno task run -- config init openai-compatible-gateway --json
deno task run -- config set openai-codex --json

# Inspect local credential status and the live, subscription-scoped model catalog.
deno task run -- auth status openai-codex
deno task run -- models openai-codex

# Run through the same bounded loop and CFC mediation as the gateway provider.
deno task run -- \
  --workspace ../.. \
  --model-provider openai-codex \
  --model gpt-5.5 \
  --prompt "Summarize the cf-harness package structure."

deno task run -- auth logout openai-codex
```

The provider preference lives in `CF_HARNESS_HOME/config.json`; local
credentials and bounded refresh health live in `CF_HARNESS_HOME/auth.json` (by
default under `~/.cf-harness`). The home and files use private permissions, and
mutations serialize through advisory locks before atomic replacement. The
canonical home path and its ancestor chain are a trusted host configuration; the
stores reject a symlink at the home, target, or lock path but do not claim
descriptor-relative protection against an attacker who can replace trusted
ancestors concurrently. `cf-harness` never imports or shares
`~/.codex/auth.json`. A failed refresh does not fall back to `OPENAI_API_KEY`,
the Common Fabric gateway, or unauthenticated mode.

Direct runs resolve a provider from explicit CLI, environment, then persistent
preference. Every provider is opt-in: a run that names none through
`--model-provider`, `CF_HARNESS_MODEL_PROVIDER`, or `config set` fails with
`provider-configuration-required` rather than billing a route it never chose.
Provider resolution does not resolve or rewrite model aliases. Resume retains
the recorded provider and ignores the persistent preference; an explicit
conflicting provider is a `provider-mismatch` failure. Structured config and
auth commands use versioned JSON result envelopes. Login emits a versioned
NDJSON authorization event before its terminal result. These responses expose
connection health but no tokens, full account identifiers, expiries, or raw
provider errors.

The JSON files a run writes under its run root (`run-state.json`,
`transcript.json`, its tool outputs and the rest) hold each payment card number
in their strings and field names as words that show only its last four digits
(`src/browsing/card-numbers.ts`), though the run's models read the words as
given. So a run resumed or continued from those files reads the descriptions.
The fields that hold an identifier (`holdsIdentifier()`), such as a run's id, a
tool call's id, a digest or a path, are written as they are, since one may be
shaped like a card number. Where only the end of a field's name says that it
does, as `Ref` and `Key` do, a value with white space in it is taken for words,
and its numbers described. In a tool's output, only its own fields are, and not
what they hold. The structured result `submit_result` writes is the model's own
output. Its file, at the path the caller configured, holds the value exactly as
the model gave it, a payment card number included, and the caller that reads it
decides what becomes of it.

Resume a root run with `--resume-run <run-root-or-run-state.json>`. Codex resume
keeps the recorded provider, model, exact credential owner, and encrypted
provider continuation; requesting another model is rejected before credentials
or provider traffic. Child runs are recorded with their root/parent lineage and
cannot be resumed directly as top-level runs—resume the root run instead. A
resume also keeps the CFC enforcement mode the run recorded, which is the mode
its tool policy and sandbox transport floor read: a resume that states no dial
inherits that mode (recorded as source `inherited`) rather than falling to the
harness default, and a resume whose configuration resolves any other mode is
refused naming the recorded mode and the requested one. Both a stated
`--cfc-enforcement-mode` and a fabric session raised to `enforce-strict` above
the recorded mode reach this refusal; restating the recorded mode resumes
silently. The environment forms of the harness dial
(`CF_HARNESS_CFC_ENFORCEMENT_MODE`, `CF_CFC_MODE`) are ignored on a resume, the
way `CF_HARNESS_MODEL` is: they name the posture a fleet starts its runs at, not
a decision about a run whose mode is already recorded. Library callers receive
the same guards: `runTranscript()` binds the first selected Codex model into run
state and cannot override a resumed binding, while a whole-tree restorer must
supply a matching typed `subagentResumeContext` when it reconstructs a child
beneath its trusted root/parent session.

Start a new root run from a checkpoint with
`--continue-run <run-root-or-run-state.json> --prompt="Next request"`.
`--prompt-file` and positional text also supply the required new message.
Continuation gets a new run id, records the predecessor in its lineage, and
leaves the predecessor's artifacts and result untouched. It seeds the model with
history through the last complete tool-call checkpoint, excluding turn-local
notices persisted with `turnLocal: true`. Older artifacts have no such marker,
so unmarked notice text remains ordinary history. The marker is omitted from
provider requests. A dropped tail or a recorded status other than `completed`
adds the cause-neutral interrupted-turn notice before the new message; a run
with no complete checkpoint is refused. The harness always rebuilds the system
message from this invocation's flags, the recorded task classification, and the
new result contract. Tools, host mounts, fabric mounts, skills, pattern index,
and depth use this invocation's configuration. Only additional instructions
default to the recorded ones; `--system-prompt` replaces them. Output mode comes
from this invocation, defaulting to `operator` when `--output-mode` is absent.
Runs without recorded instruction defaults are refused before any model request.
A run bound to one exact prompt value cannot be continued, because the binding
does not cover a new prompt. A run whose artifacts link outside its run root
cannot be continued.

Continuation explicitly retains the prior handle table, result schema, research
context, CFC record, and prompt-slot binding. The CFC record carries the label
of all the prior run read into the new run's model context, so a run whose read
ceiling and observation policy do not admit that label is refused before any
model request (CFC §13.13.19.14). Both batch continuation and chat turns use the
same next-run builder. Research retains the latest orientation and two latest
answers, marked historical. Grants, skills, and turn guidance are re-established
as turn-local context before the new input. Skill-context handles expire as they
do between chat turns. The new result defaults to `result.json` under the new
run's artifact directory; `--structured-result-path` can name another new path
without repeating the recorded schema. An explicit schema must agree with the
recorded one. Output paths that overlap the prior run's artifacts or result are
refused. Continuation shares resume's provider, credential owner, read-ceiling,
sandbox-runtime and CFC-mode checks, also refusing a changed model or a subagent
source. It cannot be combined with `--resume-run` or `--skill`. `--task-tags`
and `--task-domains` remain refused because they classify a new task, rather
than a follow-up.

A follow-up accepts `--image` and `--input-cell` with the same formats and
limits as a first run. Images are snapshotted under the new run's artifact
directory and attached to its new prompt. New input cells mint handles into the
carried table, so earlier tokens still resolve. Attachment names are retained
across continuations. An input cell that gives a held name to the cell the name
already stands for adds nothing, so a host may attach on a follow-up what it
attached before. One that gives a held name to any other cell is refused before
any model request, and so is a piece address spelled by slug under a held name,
since the check compares the references as written. `assignedPieces` also
carries forward. When no new input cells are supplied, their confirmed slugs are
announced as attachments, as in later chat turns.

The gateway and subscription routes have different billing, workspace policy,
retention, and model availability. The model catalog is read live from the
selected subscription; an explicit unavailable model fails instead of being
silently substituted.

### Loom subscription binding

Local single-user Loom uses the exported `createLoomLocalCfHarnessHost()`
factory and the package entrypoint in `src/loom-local-host-main.ts`. The host
requires an explicit, absolute, normalized `CF_HARNESS_HOME`; strictly resolves
the persisted provider from that home's `config.json`; and fixes the credential
owner to `local`. It uses that same home's `auth.json` only through cf-harness's
credential-store and resolver APIs. It never reads or imports the ordinary Codex
CLI login.

```bash
CF_HARNESS_HOME=/canonical/private/home CF_HARNESS_SANDBOX_RUNTIME=runsc \
  deno run --no-lock -A src/loom-local-host-main.ts batch -- \
  --workspace ../.. --prompt "Summarize this workspace."

CF_HARNESS_HOME=/canonical/private/home CF_HARNESS_SANDBOX_RUNTIME=runsc \
  deno run --no-lock -A src/loom-local-host-main.ts interactive -- \
  --chat-session-db /private/runtime/chat.sqlite
```

Both name the sandbox runtime, `runsc`: this host takes no default, and refuses
a run that names none ([Sandbox runtimes](#sandbox-runtimes)). Name its binary
and rootfs as well, with `CF_HARNESS_RUNSC_BINARY` and
`CF_HARNESS_SANDBOX_ROOTFS`, as Loom does.

The entrypoint serves both execution shapes. It rejects missing or invalid
provider configuration, and reads only the persisted preference from that
home—the environment and CLI selections direct runs accept are not consulted.
Codex preflight reads bounded connection health without refreshing; an expired
credential refreshes only in the serialized resolver immediately before model
traffic. Disconnected and reconnect-required Codex configurations return
`provider-auth-required` without contacting Codex or the gateway. Resumed runs
must match the recorded provider, model, fixed owner, auth source, and an opaque
digest of the canonical home. The path itself is never written to provider
binding metadata. Runs and durable chat sessions created before this complete
binding existed are deliberately not resumable through the local adapter; it
fails closed instead of guessing which credential home or billing route created
them.

Batch argv is a prompt run and nothing else. `--help` and
`--describe-capabilities` answer without reading provider or auth state; every
other argv is bound and executed, so argv led by a CLI subcommand — `auth`,
`config`, `models`, `whoami` — is rejected as `invalid-request` rather than
billed as a prompt whose text happens to read like a command. Run those against
the cf-harness CLI itself. The leading token is what decides, so positional
prompt text opening on one of those four words is refused the same way; pass it
through `--prompt` to send it as prompt text.

Batch startup failures are one `cf-harness.host-failure` JSON object on stderr.
Interactive startup failures remain on the NDJSON chat protocol so hosts that do
not consume stderr still receive the stable provider error code. Those failures
carry `retryable` in HTTP's `Retry-After` sense — set only where waiting alone
can clear the blocker, which among startup blockers means an unreachable
provider and nothing else. An unauthenticated or unconfigured provider needs
someone to act before a retry means anything, so it stays unset, as does a host
that broke unexpectedly and cannot say. A failure is `invalid-request` only
while the argv and the recorded binding are still being checked; once a run
starts being built, an infrastructure fault reports `internal-error`, so a host
can keep a retry policy keyed on the code. A resume that cannot be reconciled
with the run it names is neither of those — a requested setting contradicts the
recorded one, or the record lacks something a resume needs — and reports
`provider-mismatch`, with a message naming what was refused, whether the CLI
refused it or the engine did. Run state, manifests, reports, child manifests,
and structured batch results record only provider, the non-secret auth-source
label, and the fixed owner reference.

Hosted or multi-user Loom must not reuse this single-user adapter. A trusted
multi-user host must instead:

- require the initiating user to connect ChatGPT/Codex explicitly;
- put `modelProvider: "openai-codex"` and a `cf-harness.credential-owner-ref` in
  the Loom run manifest;
- resolve that opaque owner in Loom's encrypted secret backend and inject an
  owner-bound credential resolver/model client into `cf-harness`;
- create one interactive service instance per authenticated credential owner; do
  not multiplex owners through one service process;
- apply the same host-verified binding to batch dispatch before enabling Loom.

Tokens and account ids must not be placed in manifests, Cells, Spaces, stdio
messages, session databases, command lines, or artifacts. A Loom Codex run
without an authenticated owner reference or injected resolver fails closed. For
interactive service processes, inject the owner-bound client through
`basePromptLoopOptions` and its matching full owner reference through
`credentialOwner`. The service constructor rejects Codex without this fixed
process owner. Do not accept an owner or token through the NDJSON request.

The multi-user library seam remains available, but its host still must
authenticate the initiating principal, enforce workspace policy, and prove
cross-user isolation before product rollout.

The manifest-side, non-secret selection looks like:

```json
{
  "type": "cf-harness.loom-run-manifest",
  "version": 1,
  "source": "loom",
  "modelProvider": "openai-codex",
  "credentialOwner": {
    "type": "cf-harness.credential-owner-ref",
    "version": 1,
    "ownerKey": "loom:principal-opaque-id",
    "tenantKey": "loom:tenant-opaque-id"
  }
}
```

Local open-weight model via any OpenAI-compatible server (llama.cpp shown; LM
Studio, vLLM, and Ollama's `/v1` endpoint work the same way):

```bash
# Serve the model locally (downloads on first run, ~63GB):
llama-server -hf ggml-org/gpt-oss-120b-GGUF --ctx-size 0 --jinja --port 8080

cd runtime/cf-harness
deno task run -- \
  --workspace ../.. \
  --gateway-base-url http://localhost:8080/ \
  --gateway-auth-mode none \
  --model gpt-oss-120b \
  --prompt "Summarize the cf-harness package structure." \
  --print-transcript
```

The gateway can also be selected via environment, which lets callers such as
Loom switch to a local model without threading new flags:

```bash
export CF_HARNESS_GATEWAY_BASE_URL=http://localhost:8080/
export CF_HARNESS_GATEWAY_AUTH_MODE=none
export CF_HARNESS_MODEL=gpt-oss-120b
```

CLI flags take precedence over these variables. `CF_HARNESS_MODEL` is ignored on
`--resume-run`; an explicitly different `--model` is also rejected for Codex
runs because its encrypted continuation is model-bound.

### Request provenance

Every request the harness sends to the gateway says what caused it, so gateway
traffic can be read by the workload behind it rather than as one undivided
stream. The values travel as `x-cf-harness-*` headers and, condensed, inside the
`User-Agent`:

| Field       | Meaning                                                              |
| ----------- | -------------------------------------------------------------------- |
| `invoker`   | `cli`, `test`, `integration-test`, `ci`, `loom`, or `service`        |
| `command`   | the subcommand: `auth`, `models`, `whoami`, or `prompt`              |
| `principal` | a random label for this machine, drawn once and kept                 |
| `session`   | a fresh identifier per process, so one run's requests group together |
| `ci`        | `github:<workflow>:<run id>`, naming one continuous-integration run  |
| `dispatch`  | the dispatch class, when a Loom run manifest asked for one           |
| `agent`     | `claude-code` or `codex`, when running inside one of their sessions  |
| `service`   | the service that launched the harness, when one did                  |

`invoker` is worked out from the environment: `ENV=test` names the unit suite,
`GITHUB_ACTIONS` or `CI` a continuous-integration run, `OTEL_SERVICE_NAME` a
service, and anything else a person at a terminal. `CF_HARNESS_INTEGRATION=1` is
the one a person declares, and reports `integration-test`. A Loom run manifest
sets it to `loom`, along with the dispatch class. `CF_HARNESS_PRINCIPAL`
supplies a principal.

`agent` says which coding agent's session the harness is running inside, from
`CLAUDECODE` for Claude Code and `CODEX_SANDBOX` for the Codex CLI, both of
which those tools export to every process they spawn. Only which variable was
found is reported, never its value. An absent `agent` says no coding agent is in
the picture, which is what a person at a shell or a locally launched service
reports. The field is orthogonal to `invoker`, so a Loom dispatch started from
inside a Claude Code session reports both.

A service reaches this through `OTEL_SERVICE_NAME`, which it already sets to
name itself for tracing. Every process it spawns inherits the variable, so a
harness a service launches reports `invoker=service` and carries the service's
own name in `service`.

No filesystem path and no git metadata contributes to any field. An absent field
means the value was not there to read.

The principal is generated on first use and kept in
`$CF_HARNESS_HOME/principal`, so nothing about the machine determines it. A
principal that could not be stored is reported as `unstable-<label>`; it lasts
for that process alone, so grouping by it undercounts.

Nothing derived from a prompt, a message, a tool argument, or a command line is
included. The subcommand comes from a closed set, so an unrecognized argument
reports `prompt`, and every value is bounded to a short run of characters that
cannot break a header or carry structure into one. A Loom manifest contributes
only its dispatch class.
[`docs/features/gateway-request-provenance.md`](../../docs/features/gateway-request-provenance.md)
holds the invariants these follow from.

The gateway's access log records the user agent of every request, so the
`User-Agent` copy is readable against the gateway as deployed. In Cloud Logging:

```text
resource.type="k8s_container"
resource.labels.namespace_name="envoy-gateway-system"
jsonPayload.method="POST"
jsonPayload."user-agent"=~"^cf-harness "
```

Requests through the Codex path (`--model-provider openai-codex`) address a
different endpoint and carry no provenance. Subagents share their parent's
client, so their requests carry the parent's session.

The harness is not the only sender. Toolshed imports these fields through
`@commonfabric/cf-harness/provenance` for the gateway requests its LLM routes
make, and opens its `User-Agent` with `toolshed` in place of `cf-harness`;
[`runtime/toolshed/README.md`](../toolshed/README.md#gateway-request-provenance)
says what it reports. A field added here is a field both send, and the gateway
removes these headers from the request by name, so adding one takes a matching
change to the gateway manifests in the infra repository.

A principal names a machine and nothing else, so putting a name to one means
asking. Each person can read their own:

```bash
deno task run -- whoami
```

Each machine prints its own principal, and the command addresses whoever ran it.
The values below stand in for that; no two machines report the same ones:

```text
principal  <this machine's principal>
invoker    cli
session    <a fresh identifier for this process>
agent      claude-code
command    whoami

The principal is a random label drawn once for this machine and kept in
the harness home. It is what the LLM gateway records for requests from
here, so when a run is traced to a principal, <that principal> is yours.

user agent  cf-harness (principal=<principal>; invoker=cli; session=<first 8 characters>; agent=claude-code; command=whoami)
```

`whoami --json` prints the same fields for a script to read. A principal covers
one harness home, so someone who runs the harness from a laptop and a dev box
has one for each, and a home that is wiped starts a new one.

No real principal appears in this document. A principal published next to the
name of whoever committed it is tied to a person for good.

### The sandbox's network

A run's sandbox reaches what its launch grants and nothing else. The limit is
the sandbox's network itself, so it holds at the address actually connected to,
for every program in the sandbox. The `bash` tool does not inspect a command's
text.

| Launch                                       | The sandbox reaches                                                             |
| -------------------------------------------- | ------------------------------------------------------------------------------- |
| nothing named                                | a loopback of its own, and nothing else                                         |
| `CFC_VM_FORWARD_PORTS` lists ports, on Linux | those ports of the host's loopback, at `host.docker.internal`, and nothing else |
| `CF_HARNESS_DOCKER_NETWORK_MODE=bridge`      | the internet, and the ports `CFC_VM_FORWARD_PORTS` lists                        |
| `CF_HARNESS_DOCKER_NETWORK_MODE=none`        | a loopback of its own, and nothing else                                         |
| `CF_HARNESS_DOCKER_NETWORK_MODE=host`        | the host's own network                                                          |

A run with a loopback of its own has runsc's `none` network: no interface but
the loopback, and no route, so a connection to any other address fails with
"Network is unreachable". A Linux run that forwards ports and names no `bridge`
has pasta's network with its outward interface down, so the same holds for every
address but the container's loopback, where pasta listens on the forwarded ports
alone. [Sandbox runtimes](#sandbox-runtimes) says how each platform builds these
networks.

The `bridge` grant is the internet as the host reaches it, so a granted run also
reaches the host's addresses on its other interfaces, and the host's local
network. On macOS the host is the VM's gateway, and every port any run on the
machine forwards into the VM is on the VM's loopback, so a granted macOS run
reaches those too.

On macOS a forwarded port is reached only on the VM's network, which reaches the
internet as well. A macOS launch that lists ports in `CFC_VM_FORWARD_PORTS` is
therefore refused unless it names `bridge`.

### Sandbox runtimes

Sandboxed tools run through one driver, `runsc`: the harness writes an OCI
bundle and invokes a `runsc` binary itself, with no Docker. A run can name it
and its settings:

```bash
deno task run -- \
  --workspace /path/to/workspace \
  --sandbox-runtime runsc \
  --sandbox-rootfs /path/to/rootfs \
  --sandbox-cfc-policy /path/to/cfc-policy.json \
  --prompt "Run uname -a and report the exact output."
```

`--sandbox-runtime` takes `runsc`, with `CF_HARNESS_SANDBOX_RUNTIME` as its
default. `docker`, the name of the Docker driver cf-harness no longer has, is
refused wherever it is named, as `invalid-request`, saying the driver is gone
and how a run is started instead; any other name is refused too. The flags in
this section are the batch CLI's; the interactive stdio entrypoint and the
interactive lane of the Loom local host refuse them and read the environment
variables alone. The console refuses the three selection flags,
`--sandbox-runtime`, `--sandbox-rootfs`, and `--sandbox-cfc-policy`, and reads
their variables alone.

Where neither the flag nor the variable names a runtime, the entrypoint's
platform decides, except for the two entrypoints Loom starts:

- **On macOS** the run uses the direct driver with the native runtime: the
  `runsc` shim, the rootfs image and the VM of the cfc-vm store that gVisor's
  macOS installer writes. The store is the directory `CFC_VM_HOME` names, or
  else `~/Library/Application Support/cfc-vm`. The run is refused, before
  anything executes, where that store cannot provide it. The refusal names the
  store and each thing that is in the way. That VM runs on Apple silicon alone,
  so a process on any other Mac is refused whatever the store holds, saying so:
  cf-harness has no other runtime to offer it.
- **On Linux** the run uses the direct driver with the native runtime: gVisor's
  own `runsc`, the unpacked kitchen-sink rootfs and the CFC policy of the store
  gVisor's Linux installer (`tools/cfc-rootfs/install.sh` in the gVisor fork's
  release) writes under `~/.local/share/runsc-cfc`. For root that `runsc` runs
  as it is. For any other user it runs rootless (`--rootless`), in a user
  namespace of its own, which the host has to allow a process that is not root:
  where `user.max_user_namespaces` is 0, `kernel.unprivileged_userns_clone` is
  0, or `kernel.apparmor_restrict_unprivileged_userns` is 1 (Ubuntu 23.10 and
  later ship that), the run is refused before the store is looked at, naming the
  parameter and the `sysctl -w` that lifts it, or running as root. A `runsc`
  named by `CF_HARNESS_RUNSC_BINARY` runs as it is, without `--rootless`; a
  process that is not root still needs the same user namespaces for pasta's
  network, and is checked and refused the same way, unless it names a `none` or
  `host` network. The run is refused, before anything executes, where the store
  cannot provide it, as on macOS.
- **On every other platform** there is no default, and a run that names no
  runtime is refused, saying that `runsc` runs on macOS (Apple silicon) and
  Linux alone. A run there names `runsc` and its settings.
- **The Loom local host** takes no default on any platform. Loom names the
  runtime of every run it starts, so a `batch` or `interactive` run that names
  none is refused, saying that Loom must name `runsc`.
- **A console launched for a Loom instance**, which is `console:launch` given
  `--instance`, takes none either, and is refused the same way: Loom chooses
  each instance's runtime, and a default could be another. The same launch with
  no `--instance` takes the platform's default.

A macOS store is set up for the default when it holds each of the following that
no setting replaces, and the default is refused when any of those is missing.
Only `config.json` is required whatever is named. The first five are refused as
symbolic links too, and so is any of them reached through a directory of the
store that is one, such as `bin`: each has to be the file or directory itself,
at its path in the store, as gVisor's installer writes it. A piece that is there
but that this process cannot use is refused for that, and named so rather than
as missing: a file it cannot open to read, and a binary it cannot execute.

| In the store            | What it is                                        | Required unless                                   |
| ----------------------- | ------------------------------------------------- | ------------------------------------------------- |
| `bin/runsc`             | the `runsc` shim, an executable file              | `CF_HARNESS_RUNSC_BINARY` names a binary          |
| `bin/cfc-vm`            | the VM daemon the shim starts, an executable file | `CF_HARNESS_RUNSC_BINARY` names a binary          |
| `config.json`           | the VM's configuration                            | always required                                   |
| `images/kitchensink`    | the directory a container names as its rootfs     | `CF_HARNESS_SANDBOX_ROOTFS` or the flag names one |
| `ext4/kitchensink.ext4` | the block image the shim runs that rootfs from    | `CF_HARNESS_SANDBOX_ROOTFS` or the flag names one |
| `policy.json`           | the CFC policy; see below                         | a policy is under the home, or a policy is named  |

A Linux store is set up for the default when it holds each of the following that
no setting replaces. Linux's `runsc` is handed the paths the store's links lead
to and reads nothing by its path in the store, so a piece reached through a
symbolic link is taken where it leads. A piece that is there but that this
process cannot use is refused for that, as on macOS.

| In `~/.local/share/runsc-cfc` | What it is                                                            | Required unless                                   |
| ----------------------------- | --------------------------------------------------------------------- | ------------------------------------------------- |
| `bin/runsc`                   | gVisor's `runsc`, an executable file                                  | `CF_HARNESS_RUNSC_BINARY` names a binary          |
| `images/kitchensink`          | the kitchen-sink image unpacked to a directory                        | `CF_HARNESS_SANDBOX_ROOTFS` or the flag names one |
| `cfc-policy.json`             | the CFC policy, which is the default one of the home, looked for once | a policy is named                                 |

The driver's `sandbox` network is the one a run has where it names `bridge`, and
on Linux also where it forwards host ports. A run with neither has runsc's
`none` network, a loopback private to the container and nothing else.

On macOS the `sandbox` network is the VM's, and only a run granted the internet
has it. The macOS `runsc` forwards each port `CFC_VM_FORWARD_PORTS` names to the
VM's loopback, which the VM's hosts file names `host.docker.internal`. Every
container on that network shares the VM's loopback and the VM's way out to the
internet.

On Linux `pasta`, from passt, gives it. Each container starts inside a network
namespace of pasta's (and, for a user that is not root, a user namespace of
pasta's too), which runsc takes as its host network. Pasta listens on each
forwarded port at the container's loopback, which a hosts file the driver binds
over `/etc/hosts` names `host.docker.internal`, and forwards it to the same port
of the host's loopback. No other port of the host is reached. Under `bridge`,
pasta also configures the namespace's other interface (10.0.2.15, gateway
10.0.2.2), which it translates to the host's sockets. It runs with
`--no-map-gw`, so the gateway does not lead to the host, but answers DNS with
the host's resolver, which a resolver configuration the driver binds over
`/etc/resolv.conf` names. Without `bridge` that interface stays down, with no
address and no route, so the kernel refuses a connection to any address but the
loopback. Nothing in the sandbox can change that: gVisor's host network neither
brings an interface up nor adds a route. A mount at or over `/etc/hosts` or
`/etc/resolv.conf` is refused. For root, pasta makes no user namespace and keeps
root, and runs in a mount namespace of its own that `unshare` (util-linux)
makes, since it then mounts its own `/proc` in the mount namespace it runs in.
Pasta starts what it runs in a PID namespace of its own, so a session's
container started under it would record pids its later calls could not find:
under pasta's network no sandbox session is offered, and the `bash` tool takes
no `session`. Pasta also clears the parent-death signal of what it runs, so the
driver runs it through `setpriv --pdeathsig KILL` (util-linux): a call that
times out, or is in flight when the runtime closes, stops its pasta, and its
container dies with pasta's namespace. Pasta shares its stderr with the call,
and writes to it before the call's command starts (root's two warnings about
user mappings, and, under `--no-map-gw` on a host whose nameservers are all on
its loopback, one saying it finds no nameserver to hand the container). The
driver's shell writes a line naming the call before it starts runsc, and the
call's stderr is what follows that line. A user id, or a kernel parameter, that
cannot be read refuses the run rather than being guessed at. Where no `pasta` is
on `PATH`, no `setpriv`, or for root no `unshare`, a run on the `sandbox`
network is refused, saying to install passt (`sudo apt install passt`) or
util-linux, or to forward no host ports and name no `bridge` network. A run on
any other network needs none of the three; a process that is not root still
needs user namespaces for the store's rootless `runsc`, as above. Host ports
listed beside the `none` or `host` network, which forward nothing, are refused
on Linux.

A defaulted macOS run takes its CFC policy from
`$HOME/.local/share/runsc-cfc/cfc-policy.json` where that file exists, and
otherwise from the store's own `policy.json`. gVisor's release installer writes
that file; a store built from source has one only if someone put it there. The
default is refused where neither is there, because a run enforces CFC unless
told otherwise and an enforcing run with no policy cannot start. That refusal
comes before the enforcement mode is looked at: a non-enforcing mode such as
`--cfc-enforcement-mode observe` alone does not get past it. A run on the
default without a policy names the policy as empty, with
`--sandbox-cfc-policy ""`, and a mode that does not enforce, both. A `runsc`
setting that is named replaces the store's: a named rootfs stands in for the
image, `CF_HARNESS_RUNSC_BINARY` for the shim and the daemon beside it, and a
named policy, by `--sandbox-cfc-policy` or `CF_HARNESS_RUNSC_CFC_POLICY`, for
both defaults. `--sandbox-cfc-policy ""` names none, and the run then starts
only in a mode that does not enforce: an enforcing mode is refused as the run
starts. `--sandbox-rootfs ""` names no rootfs, and the default, which runs only
from one, is refused for it.

Two more things refuse the default, each before anything executes:

- **A policy that cannot be read.** A default policy the harness could not look
  at, or that is there and could not be opened, is not known to be one a run can
  use, so the next default does not stand in for it. The refusal names the file
  and the reason. A named `runsc` is refused the same way. A policy that is not
  there is absent, and so is one whose path runs through a file, such as a home
  that is not a directory.
- **A store given by another path than the one it is at.** The driver hands the
  macOS `runsc` the rootfs by the path the file system has for it, and that
  `runsc` recognizes one of its store's images by comparing the path as written
  with the store's as it was given. A `CFC_VM_HOME`, or a home, that reaches the
  store through a symbolic link would therefore start containers with an empty
  root, so it is refused, naming the path to set `CFC_VM_HOME` to. `/tmp` on
  macOS is such a link.

The settings of the Docker driver are gone with it. Its flags,
`--sandbox-image`, `--sandbox-docker-runtime`, `--cfc-result-dir` and
`--cfc-invocation-context-dir`, are refused as flags an entrypoint does not
take. Its variables, `CF_HARNESS_SANDBOX_IMAGE`,
`CF_HARNESS_SANDBOX_DOCKER_RUNTIME`, `CF_HARNESS_RUNSC_CFC_RESULT_DIR` and
`CF_HARNESS_RUNSC_CFC_INVOCATION_CONTEXT_DIR`, are read by nothing, so an
environment that still exports them runs as if it did not.
`CF_HARNESS_DOCKER_NETWORK_MODE` is not one of them: it names the driver's
network, below, and keeps its name.

A named `runsc` takes the settings named with it and the defaults the
[current-state reference](docs/CURRENT_STATE.md#sandbox-runtimes) lists for
them: its binary is `CF_HARNESS_RUNSC_BINARY` or a `runsc` on `PATH` rather than
the store's shim, and it never takes the store's own policy. On macOS a named
`runsc` given no rootfs runs the kitchen-sink image of the same store the
default would, the one `CFC_VM_HOME` names, else the one under the home; on
Linux it runs the kitchen-sink rootfs of the Linux store under the home.

The batch CLI's operator summary has a `sandbox` line saying which runtime the
run used and whether it was named or defaulted, such as
`sandbox: runsc (default on macOS: the native store at <store>)` or
`sandbox: runsc (named by --sandbox-runtime)`. The run's recorded runtime
description carries the same fact as `selection`.

A run stays on the runtime it started on, and so does an interactive session,
since another runtime need not read the CFC labels of a run's files where that
one kept them. A run's state records its runtime as `sandboxRuntime` from the
moment its engine is built. A run whose state records the Docker driver, as
`docker` or as a capability snapshot of kind `docker-runsc-cfc`, is still read,
and a `--resume-run` of it is refused with `provider-mismatch`, saying the
driver is gone and to start a new run. A turn of a stored session that records
`docker` is refused the same way, saying to start a new session. A record that
names a runtime this cf-harness does not know is refused too. A run recorded
before runs recorded their runtime is held to the runtime its capability
snapshot describes, where it has one; only a run with no such description, and a
chat session stored before sessions recorded a runtime, is bound to `runsc` on
its next resume or turn, as the
[current-state reference](docs/CURRENT_STATE.md#selection) sets out.

A run on the native default is a run on the direct driver, with everything the
rest of this section says of that driver, and these differences of platform:

- **On either platform**, a workspace or a writable host mount that holds the
  `runsc` binary, the rootfs or the policy is refused, since the sandbox could
  rewrite them, and so is a writable mount inside the rootfs. On Linux, given a
  home, the whole `runsc-cfc` store under it is held both ways, unused sibling
  images included: it may not lie inside a writable mount, and no writable mount
  may lie inside it. On Linux those are the store's own pieces under
  `~/.local/share/runsc-cfc`, so a run whose workspace is the home directory
  names another workspace; the refusal says that the runtime was the default.
- **On macOS**, a writable mount that lies inside the cfc-vm store, or that
  holds it, is refused too, for any `runsc` run, whatever binary, rootfs and
  policy it names, because the macOS `runsc` runs from the store. And a run
  reaches forwarded host ports only where it is granted the internet, since only
  the VM's network reaches them.
- **On Linux** there is no VM; the `sandbox` network is pasta's, above, and the
  host is reached at `host.docker.internal` on the ports `CFC_VM_FORWARD_PORTS`
  lists alone.

The driver keeps its `runsc` state under the run's own scratch directory and
registers nothing anywhere. The `runsc` it invokes is gVisor's own on Linux, and
on macOS the darwin build from the sibling `gvisor` repo, which forwards the
same command line into one VM. Its settings are `--sandbox-rootfs`
(`CF_HARNESS_SANDBOX_ROOTFS`), `--sandbox-cfc-policy`
(`CF_HARNESS_RUNSC_CFC_POLICY`), `CF_HARNESS_RUNSC_BINARY`, and
`CF_HARNESS_DOCKER_NETWORK_MODE`.

The direct driver passes `--cfc` to `runsc` exactly when a CFC policy is
configured, and an enforcing run without one is refused before anything
executes. With no policy named, it uses the one at
`$HOME/.local/share/runsc-cfc/cfc-policy.json` where that file exists. That is
the only default of a named `runsc`; the store's own `policy.json` is a default
of the runtime macOS defaults to and of no other.

A pattern author granted `pattern_preview` gets an offline Toolshed and two
browsers for the lifetime of its root job. Its input and artifact transfers run
in the author's normal enforcing sandbox. The transfers admit public data and
the `prompt-injection-risk-unscreened` and `prompt-influence` caveats where the
run's observation policy and read ceiling allow them. Private data stays out of
the worker even when the author may read it. The host tracks the caveats of
requests sent over the pipe for the worker's lifetime. They stay on subsequent
replies, model observations, and saved artifacts. The worker's own reads are
checked separately. The host releases a complete reply only after a live
observation from its dedicated sentry confirms that the guest has remained
public. Compatible source updates retain the piece's state. Deploying again
opens a fresh piece in the same space. The model can read saved screenshots with
`view_image`. The worker requires the prepared pattern-build package cache and a
native runtime with `state --cfc-service-observation`.

`bash` takes an optional `session`, in a run whose CFC enforcement mode allows
one and whose network is not `pasta`'s, which a Linux run has where it forwards
host ports or names `bridge` (above). A call that names a session executes in a
container the harness keeps for the rest of the run, and a call that names none
runs in a fresh container of its own. Sessions are refused in the enforcing CFC
modes, so a run in one of them, `enforce-strict` by default, is offered `bash`
with no `session`.

The direct driver refuses a CFC policy, a rootfs, or a `runsc` binary that lies
inside a writable mount of the run, and a scratch directory that lies inside any
mount.

Every run that the batch CLI, the interactive stdio entrypoint, the Loom local
host, or the console starts on the direct driver runs its commands as root, on
every host. None of them configures a container user: only a caller that builds
the runtime itself can name one, numerically. Those runs also use the direct
driver's default scratch directory, which is made for the run with no access for
group or others, under a parent the driver verifies is this user's alone. Only a
caller that builds the runtime itself can name another scratch directory, and
that one is not verified.

[Sandbox runtimes](docs/CURRENT_STATE.md#sandbox-runtimes) in the current-state
reference is the full contract: the defaults of each setting, the runtime
description the driver records, the network-mode mapping, the session contract
and its refusals, the lifecycle of a session's process, and the trust checks.

### Model attempts and transport retry

Every request a model client issues is one `cf-harness.model-attempt` record in
the run report's `modelAttempts`, whether it got a response or not. A record
names the provider and operation, numbers the attempt against
`maxTransportAttempts`, times it, summarizes the request, and says how it ended:
`outcome` is `transport_error` when no response arrived and `http_response`
otherwise, with the status and selected headers.

A final assistant reply must contain non-whitespace text. A reply with no text
and no function tool calls fails the run with `provider-unavailable`, including
when the provider returned HTTP 200. A run that has `submit_result` or
`finish_task` gets one completion notice per prompt-loop invocation when a turn
that still offers tools follows. The notice asks it to call `submit_result` if
available, otherwise `finish_task`, with the answer or why it cannot be given. A
second blank reply fails the run. Tool-only replies continue through normal tool
dispatch. The normalized assistant message stays in the transcript, and the run
report retains the model attempts and token usage. This failure does not trigger
a retry. A Codex attempt that reached its terminal response records that
response's `status` as `terminalStatus` and the type of each of its output items
as `outputItemTypes`, which together say whether a blank reply was a `completed`
response with an empty message, a reasoning item alone, or no item at all.

A blank reply also writes `model-turn-<n>-<uuid>-empty-reply.json` beside the
run report. The UUID preserves each reply when a resumed invocation repeats a
turn number. Its `modelAttemptSequence` links to the invocation's report attempt
record; turn numbers and attempt sequences restart in each invocation. The
diagnostic names the decoder and records its decoded text length, trimmed text
length, and function-call count, with the reason it judged the reply empty.
`responseBodyExcerpt` retains response evidence as JSON, bounded to 64 KiB of
UTF-8 without splitting a code point; `responseBodyBytes` records the full
serialized size of that evidence and `responseBodyTruncated` marks a cut
excerpt. Before applying that bound, Responses evidence selects `status`,
`incomplete_details`, `error`, every `output` item with all its fields, `usage`,
and `model`. Chat Completions evidence selects the complete `choices`, `usage`,
and `model`. Echoed request fields such as `instructions` and `tools` are
excluded. Codex evidence selects the terminal fields and the complete collected
streamed output items, which supply decoder input when the terminal output is
empty. All selected fields and streamed items share the 64 KiB bound and may be
truncated, as indicated by `responseBodyTruncated`. These payloads stay in the
sidecar artifact, outside transcripts, reports, and standard output. Normal text
replies and tool-only replies write no such artifact.

A failed attempt carries the provider's own reason wherever the provider stated
one. `providerError` holds the provider's `type`, `code`, and `message` as the
provider sent them — from the body of a non-2xx response, from an in-stream
`error` event, or from a failed terminal response — and the same three fields
are in the message of the error the turn fails with, so a turn failure record, a
console `turn_failed` event, and the CLI's control failure all say what the
provider said. A provider that returns a bare `503` states no reason, and the
record carries none rather than a guess.

A transient failure is issued again before anything reaches the harness. Three
kinds qualify, and only these: a transport error, where no response arrived or
its stream was cut off before the terminal event (a read that failed, a body
that ended early, or a machine sleep); a `429` or `5xx` status; and a
provider-stated error whose type or code names capacity, rate limiting, or a
server-side fault — `server_is_overloaded` and `service_unavailable_error` among
them. Anything else ends the exchange on its first attempt: a `4xx` refuses the
request itself, a provider error naming the request cannot be cleared by
waiting, and a body that is not SSE-framed JSON is a protocol failure, not a
transient one.

Reissuing is safe because the harness dispatches nothing from an attempt that
did not complete: a model exchange has no side effect until a tool call from its
result is dispatched, and the client returns nothing until an attempt reaches a
completed terminal response. Whatever a failed attempt streamed, tool calls
included, is discarded with it. A `429` from the Codex provider is its usage
limit, which the backoff does not clear; the retry there is bounded by the same
schedule and costs seconds, not a turn.

A Codex attempt that the machine sleeps through is cut off as a transport error.
The provider can drop the connection while the machine is asleep without either
end being told, and a read of it would then wait forever. Deno's `fetch` has no
keepalive that would notice, and a Deno process gets no notice of a wake, so
each open attempt is watched by `watchMachineSleep`
(`src/model/machine-sleep.ts`): it reads the wall and monotonic clocks every
`SLEEP_CHECK_EVERY_MS`, and a wall clock that ran `SLEEP_GAP_MS` or more ahead
of the monotonic one, which does not advance while the machine sleeps, is a
sleep. The attempt's record then says so in its `errorDetail`, and the schedule
issues it again like any other transport error; the watch stops when the attempt
ends. The gateway provider does not watch yet.

The bound is `transportRetries` attempts beyond the first — three unless a
client is configured otherwise — with a backoff of `transportRetryDelayMs`
before the second attempt, doubling before each attempt after it. An attempt
that is followed by another says so: its record carries `retry`, naming the
`kind` of transient failure (`transport_error`, `http_status`, or
`provider_error`) and the `delayMs` waited before the next attempt. That kind is
why the attempt was issued again, not how far it got: a stream cut off after its
headers arrived is recorded with `outcome` `http_response` and retried as a
`transport_error`. The last attempt of an exchange never carries one, however it
ended. The backoff is waited out through an injected `transportRetryDelay`,
which is how a test drives a retry sequence without a timer.

### Session-local address handles

This is the mechanism behind the first half of
[the model](#the-model-handles-and-patterns): how a reference is rendered so
that naming something never means carrying it.

Every run keeps a session-local handle table: short opaque tokens that stand in
for cell addresses in model-visible text, so a transcript never has to carry a
full LLM-friendly link. This is how the harness renders references — there is no
flag or environment variable governing it, because it is not a mode. Artifacts
retain the raw bytes for operators, and the table itself is run state.

An address token is `cfh:a:<suffix>`, where the suffix is exactly five
characters drawn from a 30-character alphabet — the digits `2`–`9` and the
lowercase letters minus `i`, `l`, `o`, and `u` — chosen so a token survives
being retyped. Loom retrieval uses the parallel `cfh:v:` grammar for admitted
non-cell document referents, which can be delegated and consumed by the agent
result writer. It does not expose a general value-handle dereference or release
API. Token derivation is deterministic: the suffix is computed from the table's
salt (the id of the run that created the table) and the normalized address, so
the same referent yields the same token within a table and two spellings of one
address (an LLM-friendly link and the bare entity URI, say) share one token. An
interactive session carries its table from turn to turn: each turn is a fresh
run with its own run id that starts from the session's table, keeping its salt,
so a token from an earlier turn resolves in a later one and an address held
already keeps its token. A suffix collision re-derives a fresh five-character
suffix with a counter mixed into the hash, so no token is ever a prefix of
another.

The table supports swapping in both directions:

- Outbound, positively-marked address forms become tokens: LLM-friendly link
  strings, standalone `of:`/`computed:`/`receipt:`-schemed entity URIs (any
  tagged hash after the scheme, `fid1:` among them), and whole single-key
  `{"@link": "<address>"}` objects. A bare tagged hash without a scheme is never
  treated as an address — schema hashes, blob ids, and slugs share that
  encoding, so only the schemed forms are positively an address. Occurrences the
  runner cannot parse, and `@link` strings that are not entity addresses
  (`opaque:` handles among them), pass through unchanged.
- Inbound, every token the table holds becomes its canonical LLM-friendly
  reference string; a well-formed token the table does not hold is left
  untouched.

The table is run state: it is persisted in `run-state.json` alongside the
transcript and policy evidence, and a resumed run (`--resume-run`) carries its
table, so tokens stay stable across resume. An interactive session also commits
the table with each checkpoint, and the next turn's run starts from it, less its
skill-context entries: an acquired skill's scripts are recorded on the run that
acquired them, so a later turn holds no such handle and acquires the skill
again.

The prompt/tool loop applies the swaps at three seams. Successful tool output
bound for model context carries tokens, while the persisted tool-output artifact
keeps the raw addresses. Model-authored tool arguments resolve tokens back to
canonical references before policy evaluation, summarization, and dispatch —
except for `finish_task`, whose user-facing sentence remains text, and
`delegate_task`, whose `goal` and `context` reach the child verbatim: a token
there is not resolved at the parent boundary, and is instead seeded into the
child's table when the parent holds it (see "Handles across a delegation"). Its
`skillHandle` and `patternRefs` fields are resolved separately on the trusted
side: materializing stored skill text and rebuilding selected pattern-search
records are those parameters' whole point (see "Skill by handle" and "Pattern
references by search record" below). And a sealed subagent structured-return
string whose raw value names an address comes back as a token rather than an
opaque `@link` object; the return's `linkedStringCount` counts only the
positions still sealed. Denial-path tool messages are not swapped; that
coverage, value handles, and an explicit release/readback mechanism are listed
in [docs/ROADMAP.md](docs/ROADMAP.md).

#### Well-known grants

A run configured with a Fabric session seeds a handle when any of
`describe_handle`, `run_pattern`, `read_value` or `call_verb` is allowed,
including when no tool allow-list is configured: before the first model turn,
the CLI establishes the session, mints a token for the space's piece registry —
the same discovery root behind `cf piece ls` — and one for each configured
connector grant (a read-only connector database, described with its label, CFC
classes, account identity, row count and newest observation), and announces them
in a context message pairing each token with a harness-authored description. The
`describe_handle` instructions in that message appear only when
`describe_handle` is allowed. The address stays trusted-side in the handle table
like any other entry. This is what lets an agent find pieces to compute over
without an operator handing it references one by one: discovery is `run_pattern`
over the granted token, not a tool of its own, and `describe_handle` answers the
registry's shape like any other reference.

What the model receives is a token and fixed prose, never data. Reading anything
behind the token means running a pattern over it, or `read_value` once
`describe_handle` has answered for it, where the CFC boundary rules as it does
for every other flow — in particular, a piece's `$NAME` is a value, and a name
computed from labeled data taints a name-listing pattern's result, which strict
enforcement refuses whole. A refused name read leaves the name unknown. A
pattern can return entry references without reading values, with addresses
returned as tokens through the ordinary outbound swap.

The grants are recorded in run state (`wellKnownGrants`), replayed rather than
re-minted on resume, and reported in the operator summary as `fabricGrants:`. A
session that cannot be established leaves the run to proceed without its grants,
and the CLI says so on stderr rather than staying silent. The grant list is
designed to grow; the identity's profile is the expected next entry.

#### Input cells

Input cells are host-supplied references: explicit operator attachments or named
targets retained from a completed interactive turn. Both use the same space
checks and handle-minting path; their values remain in the fabric.

`--input-cell <name>=<link>` (repeatable) passes a cell into the run by
reference: a cell populated in the space before the run exists, handed to the
run as its input. Cells are the runtime's medium of exchange; the handle minted
for one is only how the harness names a cell to a model that cannot hold
addresses. The model is told the token and the operator's `<name>` for it,
nothing more: the run's inputs reach the model from its first turn while their
values stay in the fabric, so a prompt never holds a literal it could inline or
pass on by accident. No shape is stated on the flag, by rule: an input cell
carries its own declared schema in the fabric — the same place its CFC labels
live — and `describe_handle` answers from that declaration, so there is one
source of truth and nothing an operator-written view could drift from or quietly
claim. A run granted `read_value` can read an input's value once
`describe_handle` has answered for it; that value arrives as a tool result,
measured against the release ceiling like any other, and its label joins the
run's model context.

A `<link>` may also be a piece's NAME: `pattern:<space>/<slug>`, or the bare
`<slug>` meaning a piece in the session's own space. That is what a surface
holding a rendered piece has — the id a piece sits at does not cross to a client
— so the session resolves the name to the piece's address before it mints, and
what the handle table holds is the address either way. The model is told no more
than it is told for a reference. It names a piece, not a cell inside one: a path
after the slug is refused, and the general cell case is CT-2319's. The retired
`piece:` spelling is not read as an address.

A qualified name is resolved in the session's own space or not at all. The space
in `pattern:<space>/<slug>` is spelled by its DID, or by the legacy name a
session opened it by. A name for a space that has none, and any other space, is
refused rather than answered with this space's same-slug piece, because the same
slug in another space is a different piece. A bare slug is unaffected: it names
no space to disagree about.

An input cell names a task target, so failure is closed and loud rather than
tolerated: a malformed argument is a usage error, and a reference that does not
parse, targets an unadmitted space, names a piece the space does not hold, or
arrives on a run without a fabric session fails the run before the model is
involved. The cells are recorded in run state (`inputCells`), replayed rather
than re-minted on resume, and reported in the operator summary as `inputCells:`.
A continuation retains those names and tokens and appends its new attachments. A
held attachment name stays available to the cell it names and is refused for any
other.

#### Inspecting a handle's shape

A token says nothing about what it refers to, and an agent handed one cannot
write a line of code over it without knowing the shape of what is there.
`describe_handle` closes that gap without opening the data: given a token, it
reports the shape of the referent, the path segments — what field of what piece
the token names — the CFC labels the referent carries, and never the value.

```json
{
  "token": "cfh:a:k7m2q",
  "known": true,
  "hasSchema": true,
  "schema": {
    "type": "object",
    "properties": { "doubled": { "type": "number" } }
  },
  "path": ["doubled"],
  "labels": [
    {
      "confidentiality": [["https://commonfabric.org/cfc/atom/Space"]],
      "integrity": ["https://commonfabric.org/cfc/atom/ExternalIngest"]
    }
  ]
}
```

Labels answer from the same read as the shape, wherever the run has a session to
read through, and they are a different fact from the schema: a cell's labels
live in its own metadata rather than on its declaration, so a referent can carry
a full label map and state no shape at all. Only atom TYPES cross — the URLs
naming what a value requires and what it carries — and never an atom's other
fields, which say what a label was computed FROM. `confidentiality` holds one
entry per clause, each listing the atom types that satisfy it, because a clause
of several types is satisfied by any one of them and flattening that would
report a weaker requirement as a stronger one. An empty list says the space
holds no label; no list at all says the run had no session to ask.

Two sources can answer for the shape, in this order. The referent's own declared
schema, read through the run's fabric session when it has one: a piece's
document schema is the result schema of the pattern behind it, which is exactly
what an agent holding a handle to that piece would be wiring into a pattern of
its own. Failing that, the schema the mint recorded out of the harness's own
work — a `run_pattern` result reference carries the compiled pattern's result
schema, which compilation produced anyway, and the entry is marked
`schemaSource: "harness"`. A run with no session still answers from its own
table, so shape stays inspectable in every run that has handles at all. A token
the run's table does not hold comes back `known: false` rather than as an error,
since a token from another run simply names nothing here.

**A referent that declares nothing and is a database is the third source, and
the one place the tool reads a value.** Some referents state their contract in
their value rather than in their metadata, and a SQLite database handle is the
case that matters: an injected connector database arrives as a cell nothing
declared a schema for, whose value carries the table schemas the database was
created under. The rows are in the database file, which nothing here opens. So
where no schema was declared and the value is a database handle, the reply
carries `database` instead of `schema`: `tables`, one property per table whose
own properties are that table's columns with their types, and `labels`, the
distinct labels those columns declare through `ifc`, each reported once however
many columns carry it and none naming a column. The tables go through the same
reduction every disclosed schema does, so the table- and column-name channels
are bounded exactly as a property-name channel is and the columns' annotations,
prose and defaults do not ride out on the schema; only columns that reduction
kept contribute a label. The read is conditional on nothing being declared, so a
referent that states its own shape is never opened.

**How full each of those tables is answers beside the contract, under `fill`.**
One entry per disclosed table: `rows`, every row the table holds, and `nonNull`,
one count per disclosed column saying how many of those rows carry a value there
rather than NULL. A column reading `0` beside a non-zero `rows` is filled on no
row at all, so a query filtering on it matches nothing — and an empty result
from such a query is indistinguishable, from inside the pattern, from a source
that is genuinely empty. That is the difference these counts buy, and it is the
reason they are worth the one quantity this tool reports: no row, no cell value
and no column's contents cross with a count, and no predicate a caller chose is
ever counted — a count is taken of a whole table and of whole columns, or not at
all. A table that could not be counted reports `unread` with what refused it,
never `0`, since zero rows and unknown rows are the two readings the counts
exist to separate. `fill` is absent entirely where the run's storage provider
offers no query, which claims nothing about any table rather than reporting them
all as empty.

Without it a database reads as an opaque value, and the code an agent writes
over an opaque value is code that treats it as one — stringifying a handle and
handing it to a language model rather than issuing a query against it.
[`docs/common/capabilities/sqlite.md`](../../docs/common/capabilities/sqlite.md)
is what a pattern does with the answer.

**What is disclosed is structure and only structure**: property names, types,
nesting, required-ness, array and object composition, a `type` from the schema
vocabulary, a `format` from the small known set, a recognized `scope` (`space`,
`user`, `session`, or `any`), and a local `$ref` with the `$defs` it points
into. Scope annotations survive at every schema depth so a composing author can
declare the same scope on the corresponding input. Definition names are not part
of that: every `$defs` and `definitions` key is replaced by an opaque `d0`,
`d1`, … and every `$ref` that resolves to one is rewritten to match, so the
reported schema stays referentially valid while no name its author chose for a
definition crosses. A `$ref` that resolves to nothing — a pointer into a `$defs`
the schema does not declare — is dropped rather than reported, since there is
nothing left of it but its author's text.

**What is not disclosed is anything a value or a word can hide in.** A JSON
Schema is a place to put data: `const`, `enum`, `default` and `examples` carry
values outright, and `title`, `description`, `$comment` and `pattern` carry free
text whoever authored the schema chose. Every schema this tool reports is
therefore REBUILT from an allowlist of structural keywords rather than copied
with a few keywords deleted — at every depth, through `properties`, `items`,
`$defs`, and every combinator — so a keyword nobody anticipated is absent rather
than disclosed. A `required` name that no property declares is dropped too: that
is a string, not structure. Numeric bounds, string patterns, unrecognized scope
values, and Common Fabric schema extensions other than `scope` do not cross
either.

The schema is also reduced to a bounded depth. Past a nesting depth no authored
schema reaches, a subschema reports as the empty shape `{}`, the same answer a
schema that refers to itself gets. A deep or cyclic schema therefore yields a
smaller shape, never a failed call: reduction has no failure mode for
`describe_handle` to propagate.

That reduction is what makes the fabric-side read safe to allow. The schema a
piece declares was authored by someone other than this run — quite possibly a
person — and prose, values, and definition names do not cross the line at all.

**Property names are the residual channel.** They are author-chosen text, and
after the reduction above they are the only such text in the output. An agent
needs the names of the fields to write code over the data, and nothing stops the
author of a schema from putting other text in a name. That is an open problem. A
reader of a reported schema should treat property names as coming from whoever
wrote the schema.

Being the one channel that crosses, they are also the one channel that is
bounded. At most 200 properties of a single object are named, a property name
longer than 128 characters is not named at all, and an object that omitted any
of its properties for either reason reports `additionalProperties: true` — so a
shortened list is never presented as the whole of them. A name past the limit is
omitted rather than shortened: a truncated name is the name of nothing, and code
written against it would read a field that does not exist. Both bounds sit far
above any schema a person writes; they are there so that an arbitrarily wide one
cannot fill a model's context with names, not as a boundary on what may be
disclosed.

The reply is also scrubbed of bare fabric identifiers, exactly as
`run_pattern`'s diagnostics are, and the scrub reaches property names at every
depth as well as the reply's own text. A property name is author-chosen, so a
document whose schema names a field with a DID or a bare tagged hash would
otherwise put that identifier into model context through the one channel that
crosses.

Disclosing shape follows the session's reference admission: a run holding a
token can describe an address in its own space or a foreign space the operator
admitted with `--fabric-foreign-spaces`. An unadmitted foreign address is not
read. That check is on the address, not on everything reachable from it: reading
the document's declared schema resolves whatever links the document itself
carries, and link resolution is not space-bounded. What bounds it in practice is
that the model chooses the handle and never the path taken from it, and that
whatever comes back is reduced to structure before any of it crosses. An address
the session can state no shape for is reported as shapeless rather than as a
failed call.

`describe_handle` is declared `effectClass: "read"`. It reads no value except a
database handle's own table declaration, and — where that handle names a
database it can query — the count of its rows and of the non-NULL values in each
disclosed column. It reports no datum from any of them: a count is derived from
every row and identifies none, it is taken of a whole table and of whole columns
rather than under a predicate a caller chose, and no cell value crosses with it.
Answering from the fabric establishes the run's fabric session — loading the
identity key and opening a remote connection — so the first call in a run
carries that cost and that effect.

Shape is also what makes a chain of steps checkable. An orchestrator that passes
a reference from one step to the next can confirm the reference is the kind of
thing the next step expects — before it runs, and without reading the data
flowing through it.

#### Handles across a delegation

A child resolves the parent's tokens through its own boundary, against a table
the delegation seeds. When the parent delegates, the tokens written into the
`goal` and `context` are looked up in the parent's table, and each entry that
resolves is copied verbatim — same token, same reference — into a fresh table
salted with the child's run id. A research handle written there brings the
address entries its kit binds as inputs with it. Nothing else crosses. A token
the parent held but did not write into the delegation is not in the child's
table, so the child cannot resolve it; it stays the inert text an unknown token
always is. This is the privilege boundary: what a subagent can reach by
reference is exactly what its delegation handed it, and the decomposition
structure is therefore the opacity structure.

Copying entries verbatim keeps a reference stable across the hierarchy. Minting
looks up by address, so a child minting a handle for a seeded address gets the
parent's token back, and the same address is the same token in both runs.

Returns come back the other way. The child's final text is resolved through the
child's table into canonical references, and the parent's ordinary outbound swap
mints those into parent tokens. A seeded address mints to the token the parent
already holds, so a token the child echoes round-trips unchanged. An address
only the child ever saw — a `run_pattern` result cell it created, say — becomes
a new entry in the parent's table and reaches the parent as a token the parent
can pass straight back into its own tools. The child's raw tokens never appear
in parent-facing text.

Whatever still looks like a token after that resolution is scrubbed to fixed
inert text, irreversibly. The two tables share a token grammar but not a salt,
and the parent's table is the larger one, so token-shaped text a child writes
for itself would otherwise cross the boundary untouched — the child's table
resolves nothing, and the parent's outbound pass swaps addresses rather than
tokens — and then resolve in the PARENT's table, naming an entry the delegation
deliberately withheld. A token the child holds legitimately has already become
an address by that point, so the scrub costs nothing real.

A `default`- or `pattern-author`-profile subagent inherits the parent's fabric
session, so it can call `run_pattern` itself, under the same gate as the parent:
with no session configured the tool is absent from the child's surface rather
than present-but-failing. The `browser`, `web_fetch`, and `web_search` profiles
do not offer it.

#### Skill by handle

`acquire_skill` fills this path without exposing its payload to the chooser. It
takes an exact id returned by `search_skills`, resolves the source repository's
default branch to a full commit SHA, reads GitHub's recursive tree at that
commit, and derives the candidate root from exact path-segment equality with the
discovery slug. No case folding or path normalization participates. Zero or
multiple candidates refuse, and a tree response marked `truncated` refuses
because an unread inventory is not evidence of absence.

The path whitelist is scoped to the selected candidate root's subtree, so
sibling skills and repository files outside that root do not leak into the
payload decision. Within the subtree, two things are admitted: root `SKILL.md`,
and the regular files directly under `scripts/`. A skill is a directory, and the
scripts its prose tells a model to run are part of it — prose referring to a
missing script would be a different and misleading skill. Every other path — a
reference, an asset, a package file, a directory nested below `scripts/`, a
symlink or a submodule anywhere, a filename carrying a control codepoint or
opening with a dot — refuses the whole acquisition and is returned as sanitized,
inert refusal metadata. Nothing is silently stripped, and an admitted path is
held to the filename rule rather than sanitized on the way out: `loadedPaths`
and the tool output report it as it was.

Two bounds sit beside each other and bound different things. The 256 KiB cap
bounds each admitted file's bytes. A separate count cap refuses a skill shipping
more than sixteen scripts, on the inventory and before a single one is fetched,
which is what keeps the number of requests one acquisition makes ours rather
than the publisher's.

Only after this check does the host require root `SKILL.md` to be a regular Git
tree file, stream at most 256 KiB of pinned raw bytes per admitted file, require
non-empty UTF-8, and write the instructions to a cell. The scripts stay
host-side: nothing is written into the skills root, and whether one may run is
the operator allowlist's decision rather than the acquisition's.

The successful write carries the weaker `kind: "fetch"` `ExternalIngest`
provenance variant. It records the exact pinned raw URL, commit SHA, fetch time,
and the harness-computed SHA-256 of the fetched bytes. It has no channel or
audience claim, grants no permission, and declassifies nothing. A registry hash
is not a pin and never enters provenance. The tool returns the handle and this
inert acquisition metadata; loading the handle remains a separate
`delegate_task` decision.

##### Running an acquired skill's script

The scripts land at `<artifactRoot>/.acquired-skills/<runId>/<commitSha>/<slug>`
— under the artifact root's one non-run directory, inside no run root.
`acquire_skill` runs in the parent, and the artifact tree is not a
confidentiality boundary — `bash` does not reserve it the way the file tools do
— so a script written under the parent's run root is a script the planner could
read wherever that tree is reachable. Sitting outside the run roots buys the
lifecycle and not the boundary: the acquisition asks the sandbox it would be
read from — every mount that sandbox describes, the workspace and every
`--host-mount` alike — whether one covers the directory, and refuses naming the
mount rather than writing bytes the acquiring run could read. Asked of the
sandbox rather than of the configuration beside it, because for a run handed its
runtime the configuration describes something else, and a question about what a
container can read has to be put to that container. The refusal comes before the
handle is minted, so a covering mount leaves no handle to a skill whose scripts
its own planner could have read.

The child a `delegate_task` hands that handle to mounts the directory read-only
at `/acquired-skill`, and mounts the one skill its handle names and no other.
Such a child builds a sandbox of its own — a mount is a property of the
container, so the child is given the parent's sandbox configuration plus that
one mount and builds its own sandbox from it. Every child builds a runtime of
its own, and this one's carries the mount. Building is possible only where this
harness built the parent's sandbox from a configuration; a run whose sandbox
runtime was handed in has none to extend, and its children share that runtime,
acquired skill or not. It receives `run_skill_script` and the operator's
allowlist entries for that pin, and for no other skill: the allowlist is the
run's while a child's tool surface is its profile's, and neither reaches the
other on its own. An acquisition is not an authorization — mounting the bytes
and being allowed to run one stay separate decisions, and the second is the
operator's.

What backs the tool is the mount rather than a skills root, so a run given no
`--skills-root` still offers it to such a child. Being backed is necessary and
not sufficient: the child receives `run_skill_script` only where the operator
allows skill scripts — `--allow-skill-scripts`, or an entry at that exact pin —
so a child holding the handle and the mount and nothing else has no tool to
invoke. A run that holds an acquired skill without mounting it is not backed at
all: that is the acquiring parent, which deliberately mounts nothing, and a
child that shares a handed-in runtime.

Absence of the mount is not by itself absence of the tool, so the refusal says
so rather than the tool merely not being there. A skills root backs
`run_skill_script` on its own, so a parent that has one is offered the tool
after it acquires a skill; what stops it calling the tool on what it acquired is
that it never loaded that skill — no activation names the pin, and the call
refuses `skill_not_activated`. A run that is activated for the pin and still
lacks the mount refuses `script_not_mounted`, naming the sandbox root the script
would have been addressed at: the path an acquired script is named by is the one
its mount puts it at, so without the mount there is nothing to run.

`read_skill_resource` is registry-backed throughout, an acquired skill carrying
no resource index.

It runs a script there through the same `run_skill_script` a registry skill's
goes through, under the same `--allow-skill-scripts` switch; an entry naming one
individually keys on the pin, `owner/repo/slug@<commit sha>`, in place of a
registry name, and every other gate is the same call. Activation is by the
acquisition rather than by a name — a handle activates under `handle:<token>`,
so what says the run was given this skill is an activation whose acquisition
records that pin. The digest the file is re-checked against is the one taken at
acquisition, over the bytes the pinned commit served, so a file changed on the
host between acquisition and execution refuses.

The invocation is labeled with confidentiality alone. The acquisition's
`ExternalIngest` provenance belongs on it and cannot go there: a non-empty
`integrity` array in `cfcInputLabels` makes the sandbox fail to start, which is
[CT-2302](https://linear.app/common-tools/issue/CT-2302). It rides the output
instead — the tool output and the persisted execution record carry the
acquisition as its own field, and the registry digest, size and match fields are
absent, because they name a run-start snapshot an acquired script was never in.

`delegate_task` takes an optional `skillHandle`: a handle the parent holds,
naming a cell whose string value is skill text for the child. The text is
materialized on the trusted host side at child spawn. Acquired handles carry the
`skill-context` capability and only this exact slot can consume one:
`describe_handle`, browser value binding, ordinary tool-input resolution,
delegation goal/context seeding, and child-return resolution all refuse or keep
it opaque. The authorized resolution still requires table membership, a string
value, and the same Fabric space, with a structured refusal naming the reference
on any miss before any child exists. The text is injected into the child's
context as a `<skill_context source="handle:<token>">` block beside the
profile's registry preload. For acquired text, the header also carries
`pin="owner/repo/slug@<commit sha>"` from the acquisition record. The child uses
that pin as the `skill` argument to `run_skill_script`. When a name or handle
fails registry lookup in a run holding acquired skills, the error points to the
pin in this header or the `acquire_skill` output. The parent never reads the
text, and the child never holds the handle. The return path is mediated too:
every parent-facing return of such a delegation has the exact injected payload
(and its JSON-escaped spelling) scrubbed to fixed inert text, so a child that
echoes its instructions verbatim cannot walk the payload into the parent
transcript. The scrub is deliberately no more than that — the child exists to
act on the skill, so what it did because of the text is its ordinary,
policy-mediated output.

The tree the registry scans comes from `--skills-root`, or, when the run names
none and is running out of a labs checkout, from that checkout's own `skills/`
directory — the same resolution the documentation corpus makes, and for the same
reason: a run started with no skills flag is not a run whose `pattern-author`
children were meant to author patterns with no authoring guidance. A named tree
is held to the sandbox-path rules (it must exist and stay within the workspace
or a host mount, and it is addressed inside the sandbox by that resolution); the
checkout default is read on the host only, so `--allow-skill-script`, whose
scripts run in the sandbox, still asks for the flag. Either way the resolved
tree and where it came from are recorded in `run-state.json` under `skillsRoot`
and printed in operator output as a `skillsRoot:` line.

A handle-delivered skill bypasses the registry entirely: it is transient run
state from a cell, the untrusted-acquisition complement to the trusted operator
`--skills-root`, and for the delegated path it retires selection by name — the
name-squat surface — in favor of an unforgeable table entry. It carries no
directory, so it has no supporting-resource index, and the skill-context
preamble that keeps a skill from authorizing tools applies to it unchanged. A
handle an acquisition minted is the one that can carry scripts, and whether they
run is the operator's switch — the
[acquired-script section below](#running-an-acquired-skills-script) has the
whole of it. The child's activation record carries `source: "skill-handle"`, the
token, and the digest of the exact text injected, so the artifacts say which
reference supplied the skill and what it said.

#### Pattern references by search record

`delegate_task` also takes up to eight optional `patternRefs`, each containing a
`patternId` and an optional bounded parent note. The harness resolves an id only
from successful `search_patterns` results or host-confirmed `research` records
retained by that parent run; search results are restored from its persisted
transcript on resume, while research records live in run state. It neither
trusts model-retyped metadata nor fetches the index during delegation. A known
id gives the child a neutral generated block with the record's kind, quality,
description, match evidence, import hint, argument shape, result shape, and the
note verbatim. An id absent from the parent's record is omitted from child
context and returned by name in `patternRefRefusals` with reason
`not-searched-by-parent`.

Cell handles passed as tokens, `skillHandle`, and `patternRefs` are sibling
channels of one conceptual kind: an id names hashed information stored
somewhere, attached metadata accompanies it, and trusted-side code resolves it.
They deliberately remain separate until experience supplies a concrete reason to
unify them.

### Pattern-index client

The shared signed client, search-body composition, and feedback vocabulary live
in [`@commonfabric/pattern-index`](../pattern-index/README.md). Harness
configuration and identity loading live in `src/pattern-index/factory.ts`;
composition, publication gates, the session ledger, probes, retrieval scoring,
and tools remain in this package.

### Seeding the pattern index

The corpus has two kinds of entry, with different purposes and evidence:

| Entry                 | What to build                                                                                                                                                                                                                            | How to seed and evaluate it                                                                                                                                                                                                                          |
| --------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| Raw composable reader | One deliberately plain reader per connector store, described by the table and columns it reads. Return reusable rows, readiness and errors; keep the reader independent of a particular person's question. These readers fill the index. | Verify the table and column contract against the connected store, check a settled read, and publish the reusable source with an accurate description and hashtags. Use the curated primitive seeder for readers under `patterns/product/primitives`. |
| Human-facing piece    | Start from a question a person actually has. A human guides the question and the useful result; compose indexed readers where they fit.                                                                                                  | Build through a guided harness run, open the resulting piece, verify its settled output answers that question, and have a human rate the published pattern. A model's own vote is not human review.                                                  |

Run the primitive seeder from `runtime/cf-harness` with the Fabric and index
settings configured. `deno task seed-pattern-index --dry-run --only <name>`
compiles the selected primitive and prints its identity and metadata without
publishing. Removing `--dry-run` publishes it and records its generations in
`scripts/seeded-pattern-generations.json`. Format source before seeding: the
entry identity depends on its bytes. Compilation and publication establish
neither a successful live connector read nor a useful answer for a person.

For a guided piece, pass `run_pattern` a description of the actual question it
answers. Ordinary publication requests a record; curated runs may request
immediate discoverability with
`CF_HARNESS_PATTERN_INDEX_PUBLISH_DISCOVERABLE=1`. Neither setting supplies
human approval. A pending read, withheld values, an empty preview, or a
successful compile alone does not establish that the answer is correct. Inspect
the live piece after its reads settle, including its error state and a baseline
count when a predicate returns no rows, before rating it.

Keep automated run evidence and human evaluation distinct in the seeding record.
Feedback carries the DID the caller actually holds; see the console's
[voting contract](console/README.md#voting-on-a-pattern), including the limit
when a console and its runs share a keyfile. A batch of generated pages and
model-cast thumbs-up votes is not a corpus of human-reviewed pieces.

This distinction is seeding guidance, not a new publish field. The index's
schema-derived `part`/`app` kind describes the argument shape; it does not
establish either an entry's intended audience or who evaluated it.

### Pattern generations in search

The pattern index resolves discovery itself, for `search_patterns`, private
research, and the console's Index search alike: the shared client returns its
`searchPatterns` answer as given. Each matched generation whose same-owner
successor chain is unambiguous is replaced by the chain's final discoverable
generation, once, at the earliest position any generation of the chain matched,
and the replacement names the matched generation in `supersedes`. A chain that
branches or cycles is withheld from the answer rather than failing the search,
and a replacement below the search's quality floor is withheld without bringing
back the generation it replaced. Resolution runs over the whole ranked list
before the result limit, so a successor outside the limit still takes its
predecessor's place. The service's `docs/api.md` states the rule.

Replacement metadata, quality, and signals describe the successor, and a row
carries a display `name` when the index holds or can derive one. Where the index
supports generation evidence, its combined signal summary includes an attributed
`inherited` portion: predecessor ID, publication cutoff, event counts, and
score. The harness preserves that attribution; a proven tier can come entirely
from predecessor evidence before the successor has run. Query-term counts on a
replacement are those of the generation that matched. A search is one signed
request; no catalog or metadata read accompanies it.

`getPattern`, attached pattern references, and `cf:pattern:` imports continue to
resolve the exact requested identity. Search resolution changes recommendations,
not existing compositions or the index's stored event history.

### Researching Common Fabric

`research` takes a `task`, a `purpose`, and an optional `followUpTo` naming a
research handle this run holds. A successful result names the handle minted for
its findings under `researchHandle`. Both purposes have the same tools and
limits; the question determines how much research is useful:

| Purpose            | Result                                                                                                                                    | Model turns / tool calls / read characters |
| ------------------ | ----------------------------------------------------------------------------------------------------------------------------------------- | ------------------------------------------ |
| `orient`           | An approach to the user goal using available data and composable pieces, supported contracts, optional examples, and unresolved questions | 8 / 24 / 96,000                            |
| `answer` (default) | A cited answer to a follow-up question, with a code or invocation example when useful                                                     | 8 / 24 / 96,000                            |

The tool is available to the parent and `pattern-author` whenever the run can
supply a documentation corpus or pattern index. The gateway transport uses
`gemini-3.5-flash`; the owner-authenticated Codex transport uses `gpt-6-luna`.
Research is a private tool loop, not web search or a delegable child profile.
Its `inspect_pattern` and `open_pattern_file` tools accept a bare pattern id or
`cf:pattern:<id>`; index lookups and retained evidence use the bare id.

Fresh CLI tasks tagged `author` (see task classification below), fresh CLI tasks
in the `fabric` domain run at `--depth deep`, and interactive sessions without
retained research, request an opening `orient` pass for open-ended tasks. A task
already selecting an implementation skips that automatic pass through attached
`patternRefs` or explicit markers in the request: `pattern:<space>/<slug>`,
`cf:pattern:<id>`, or `skill:<id>`. A skill id names a registered skill or an
`owner/repository/skill` address. Bare ids, paths, and prose such as "use the
named skill X" remain open unless X uses a marker. Recognition uses the existing
address parsers; it does not resolve references, acquire skills, or grant
authority. The ordinary tools do that. The parent can still call `research` for
an unresolved question. Subsequent chat turns reuse the retained findings and
let the parent request targeted answers; they do not repeat orientation. It runs
through the ordinary policy, artifacts, provenance, cancellation, and usage path
before the first parent turn. A host-supplied user message puts the result
immediately before the task. The result's `purpose` limits what `complete`
means: a complete orientation establishes a supported approach; it does not
claim that the application has been built. Both purposes can inspect pattern
source, describe handles, and return examples. Orientation's `leads` are
host-observed metadata, usable as search references for delegation, and remain
separate from inspected `patterns`. Orientation's `refinedTask` restates the
request as the intersection of what was asked and what research verified is
possible, each part bound to the grant or confirmed pattern that serves it, with
the parts nothing serves left under `missing`; the parent works, and writes a
delegation's goal, from it. An orientation that omits it is still admitted. The
current user goal accompanies narrower research questions and delegated tasks so
they retain the original context.

Orientation and the parent distinguish inputs already given, inputs findable
within the granted scope, and actions the available capabilities cannot perform.
A grant's name alone does not establish its contents. Private research can
identify an applicable space-search pattern from the index and tell the parent
how to run it. Tool and release rules govern execution; an indexed pattern does
not grant access to another store.

The action path is checked before collecting execution details: a read-only
mailbox does not establish the ability to send, and an unavailable send path
calls for an upfront limitation and an offered draft. The guidance states
capability limits and offers useful achievable work without silently
substituting a source or claiming the original goal is complete. Unavailable or
withheld evidence remains unknown; the agent follows the not-checked
verification rule and never asks for a nonexistent permission to release it.

The parent uses findings that settle a decision directly. It requests `answer`
for a specific remaining uncertainty, with `followUpTo` naming the research
handle to build on. Code is optional in either purpose and may demonstrate a
small idiom or a composable piece without expanding into a complete application.
The private follow-up receives that handle's findings with its recipe omitted,
and the host carries its evidence forward on proof: a binding it described
counts as described where this run still holds the token, and is reported as
unavailable otherwise; each of its sources is read again through the path that
first read it, and counts as cited by its old id only where the bytes still
match the digest — a source that changed is reported stale, its old id refused,
and the fresh read left in the catalog under a new id. Attached pattern
references are leads until inspected.

A fresh CLI run tags its task before assembling the prompt
(`src/task-classification.ts`) with every kind of work it calls for: `respond`,
`find`, `act`, `pieces`, `author`. A keyword rule reads the task and what the
run holds (input cells, attached patterns, a browser). A task asking to use,
call, run or invoke a verb, or to add something to "the" or "this" thing other
than a loom, while the run holds input cells, is `pieces` and `act`. When no
rule applies, the classifier assumes rather than asking a model: `find`, plus
`pieces` when the run holds input cells, plus `act` when it has a browser and
the task names an action verb the rule knows. A misread task still reaches what
it needs, since the tool allow-list does not narrow; it takes longer. A
classifier that throws falls back to every tag. The tags, the path that chose
them (`rule`, `assumed`, `fallback`), and the classification's wall time are
recorded as `taskClassification` in `run-state.json` and `run-report.json`.
`scripts/task-classification-eval.ts` scores the rule against a cheap-model
classifier over the playtest asks, by hand. The classifier also names the
domains a task's work happens in: `fabric` (held or authored pieces, the pattern
index, how Common Fabric works), `personal` (the person's calendar, mail and
messages), and `web`. Only a positive sign names one, so a question of general
knowledge, or an operation in the person's application, has none; they and what
chose them (`domainsPath`) are recorded beside the tags. Of classified runs,
only an `author` task, or a `deep` run in the `fabric` domain, gets the opening
research pass, since that pass reads Common Fabric's docs, pattern index and
source; a run that was never classified, such as an interactive session, gets it
whenever it is otherwise eligible. `src/prompt-sections.ts` says, in one table,
which tags and depths each conditional part of the prompt reaches. The parent's
orientation follows the tags: `pieces` and `author` add the code-authoring
framing (reading docs and skills, repairing code, acquiring a skill by its id),
`pieces` a short held-pieces block (the input cells are the pieces of the loom
the person is in; `describe_handle`, `read_value`, and `call_verb` read and act
on them) where any other task gets one sentence saying handles may be held,
`author` alone the piece-targeting guidance when input pieces are attached, the
instruction to verify an effect, and the revision-verification guidance,
`pieces` and `find` the held-handle and grant guidance, `find` and `author` the
findable and pattern-index guidance, `author` what research is (a private pass
that reports what to run and cannot execute) and the opening-research rule,
`act`, `pieces` and `author` delegation, `find` and `act` the Weaver command
guidance, and `act` the browser guidance. The tool allow-list does not narrow,
so a task given too few tags can still reach what it needs; a run with no
classification carries all of the orientation.

The caller chooses the run's depth before it starts, with `--depth quick`,
`standard` (the default) or `deep`; the tags say what kind of work a task is,
the domains where, and the depth how far to take it. A caller that knows more
than the keyword rule can state the tags (`--task-tags`) or the domains
(`--task-domains`, where `none` is no domain), each in place of the
classifier's, which decides any part the caller leaves out; the record says
`caller` for a part it stated. None of these grants authority. An agent-runner
local job takes `depth`, `tags` and `domains` from its request, and
`reasoningEffort` from its profile, which a request may lower but not raise. A
`standard` run's prompt has no strategy section. A `quick` run is told to do the
requested work, including its destination, and stop when evidence answers the
task and requested changes are verified, or a refusal leaves no authorized
route. Permission refusals are final; bad arguments can be repaired and an
unsupported reader can be replaced by an authorized source. Remaining unknowns
are reported without claiming completion. A `deep` run is told to search every
source of the person's data (`personal` domain) or to read several web sources
(`web`), to leave only material worth opening, and to read its result back
before it finishes (`src/strategy.ts`). A `deep` run also adds the opening
research pass for a classified task in the `fabric` domain; an `author` task
gets that pass at any depth. The effort applies to the job's own model calls and
children on its model; research keeps its own effort setting.

A tool descriptor is a contract: its name, its parameters with one-line
descriptions, and a sentence or two on what the tool does and returns. Task tags
never change them, so runs offering the same tools on the same runtime send the
same descriptor bytes for every task, in the prefix their requests share. The
rules for using a tool are guidance in `src/tool-guidance.ts`, opened as context
messages for the tools the session's backings carry and fitted to the tags with
the rest of the orientation: `author` gets writing, running and naming patterns
(the confidentiality ceiling, a query's `LIMIT`, a composed pattern's error
branch, pending results, `resultSchema`) and `pattern-author` delegation;
`author`, `find` and `pieces` get building on research (`followUpTo`, naming the
handle); `pieces` gets reading and acting on pieces (verbs, `fill`,
`rowLabelReads`, research handles); `find` and `act` get the host's commands
(`loomId`, `expectedVersion`, batching, `not_granted`) and how loom retrieval
withholds a row, when their respective command and retrieval tools are allowed.
Command-enforcement guidance is included only under `enforce-explicit` or
`enforce-strict`. `pieces` gets when to resolve a named piece, which `author`
has inside piece targeting when input pieces are attached. No targeting context
is emitted for empty inputs. A rule needed only once it fires is left to the
tool's refusal or result, which explains itself. A subagent whose profile holds
`run_pattern` carries its rules in its own system prompt.

Opening research has a durable `openingResearch` checkpoint in `run-state.json`.
The driver records pending intent before invocation, then records whether a kit
was returned together with the sanitized handoff and tool-output identity. After
interruption it reconstructs a missing handoff from the exact persisted research
result, or supplies an explicit source-free failure when no result was
persisted; neither case repeats the call. A resumed legacy run with no
checkpoint does not gain a new opening pass, and delegated child runs do not
start one. The host-context message carries only the research call, tool, and
output identity. When the raw result contains a private record,
`transcript-omissions.json` uses that identity to retain its `/researchRecord`
join to the raw tool artifact across persistence and recovery; a source-free
error records no such location. The private record remains absent from the
parent transcript and provider context. Opening activity and policy records
carry `origin: "opening-research"`; its private model usage is descendant usage
included in the root's total rather than in the parent's direct usage.

The private model can search the operator-provisioned docs and skills corpus,
read matching passages, list document outlines, open selected sections together,
search the published pattern index, inspect a pattern with its complete
multi-file program and dependencies, open bounded source-file windows, and
inspect the shape of general handles available to the calling run. It cannot
delegate, execute commands, write files, browse the web, or mutate Fabric.
Documentation sections remain complete at ingestion; an exact read returns
`nextOffset` until the section is finished. Search and reads carry the document
title and full ancestor heading path, keeping iframe guest guidance
distinguishable from ordinary compiled pattern guidance. Search can be narrowed
by a corpus-relative `pathPrefix` matching an exact document or a directory and
its slash-delimited descendants. An empty prefix selects the whole corpus.
Search returns up to ten matches with exact passages, favoring complete
paragraphs and fenced examples. `list_doc_sections` returns a paginated outline
with ids and section sizes. `open_doc_section` accepts one `sectionId` or up to
eight `sectionIds`; each read defaults to 32,000 characters and accepts a
smaller `maxChars`. A batch is admitted only if all its reads fit the remaining
total budget. Neither purpose is required to spend its full budget.

The documentation corpus is Markdown split at headings and read on the host from
the roots the run resolved, never through the sandbox mount. Configure it with
repeatable `--docs-corpus-root <path>` flags. A run from a labs checkout that
names no root defaults to that checkout's `docs/common`, `docs/development`, and
`skills`. The resolved roots and their source are recorded under `docsCorpus` in
`run-state.json` and printed in operator output. Every admitted section carries
a `Resource` integrity atom of class
`CommonFabricHarnessOperatorProvisionedReference` naming its root. Workspace
text cannot enter this corpus.

Document search passages are exact reads and may be cited; headings and pattern
search metadata alone remain leads. The private loop opens wider sections or
source files when the passage lacks the needed context. Each admitted read
records its source kind, exact location and range, total length, content digest,
and a source id derived from that identity. Repeated headings remain distinct.
An inspected pattern is confirmed only after its indexed source computes to the
requested pattern id; the narrowly identified compiler case unsupported by the
light identity path is recorded as deferred rather than misreported as verified.
An identity mismatch is always refused.

Each exact documentation, source-file, or metadata read is limited to 32,000
characters. Metadata uses the rendered argument and result types, each followed
by a `type Name = …` line for every definition it refers to by name, so a row
type such as `LedgerTransaction[]` arrives with its fields; redundant raw
schemas remain in the retained pattern record. Metadata larger than the limit is
refused before its pattern is admitted; documentation and source-file reads
support continuation windows.

Documentation reads return both the exact `section-N` selector used to reopen a
section and the distinct `documentation:*` source id used to cite that read.
Before tool-free synthesis the private loop receives a concise catalog of the
exact source ids read in the current call. If a draft claiming completeness
still cites an unread id and one of the scope's model turns remains, the loop
allows one tool-free citation-only repair against that same catalog. It never
fuzzily accepts, completes, or reopens an invented id, and the repair adds no
private tool calls or extends the scope's budget. A final answer that is not
JSON gets the same kind of turn one step earlier: one tool-free re-ask, quoting
only the parser's message, while a model turn remains. The reply is parsed as
strictly as the first answer, nothing is patched into it, and a reply that still
does not parse fails the call as malformed synthesis.

The `kit` result envelope carries the scoped findings and distinguishes
`complete` from `incomplete`. Selected patterns require verified published
identities. The private model supplies a direct-run example as an `invocation`
object matching the canonical `run_pattern` input schema; the host serializes it
into copyable JSON. It must name a selected inspected pattern and omit
`sourceText`. An optional `pattern-source` example carries an intact
TypeScript/TSX example. The private synthesis schema keeps invocation objects
and TypeScript content in distinct variants, and admission validates the chosen
scope's shape.

`inputs` contains only current general handles successfully described in the
call. Orientation's `availableHandleTokens` separately records the entire
current inventory, including handles that were not described. An empty binding
list is correct for a local-only app. Types, defaults, literals, and new state
belong in an explanation or example. A candidate's input requirements apply to
that candidate: for example, one renderer requiring SQLite does not establish a
database requirement for every mailbox renderer. Routine choices are
assumptions; only facts needed to settle this call belong in `missing`.

Every API shown in an example, comments included, must cite an exact opened
read. Every source cited by a rule or example appears in the result's source
catalog. The private prompt directs authors to canonical pattern guidance and to
the snippet's document and heading context before copying code. An iframe React
pragma is not ordinary compiled pattern scaffolding.

A complete `pattern-source` example also receives a host-side TypeScript parser
check. The kit retains the complete source, citations, and exact diagnostic
codes and locations when parsing fails, but admission marks the kit incomplete
so the parent or pattern author can correct those diagnostics locally without
repeating research. A `valid` result establishes syntax only: it does not
resolve imports, type-check, compile, or execute the example. An unavailable
parser is reported explicitly rather than treated as acceptance.

Every research result carries a `cfc` projection alongside kit completeness.
`sourceLabel` joins the existing labels known for the task, every documentation
section observed while ranking a search (including unselected leads), exact
handle descriptions, and inherited research output. `outputLabel` carries only
that join's confidentiality into later model context; retained integrity is
source provenance, not an assertion that the model-authored kit has
operator-authored authority. Opening handoffs and ordinary research results add
the output label to model context, and resume reconstructs it from the durable
result or summary. Delegation always carries the parent's accumulated model
context label, including when no research kit is selected, so omitting research
context cannot remove confidentiality acquired earlier in the conversation.

`cfc.coverage` describes metadata availability, independently of whether the kit
is complete. Every influencing surface that exposes no label is retained in
`missingLabels`; this includes each pattern-index metadata or source
observation, a handle whose exact label metadata was unavailable, and a legacy
prior-research summary with no CFC projection. The current pattern-index API
exposes neither metadata labels nor source labels, and publication does not make
its private indexed source public, so pattern-index research correctly reports
incomplete CFC coverage. No missing label is replaced with a clean label. A
failed handle-label read retains the runtime's fail-closed restriction while
reporting availability as false. One acquisition supplies both results.

The model-facing tool result contains the admitted kit and explicit guidance not
to treat an incomplete kit as complete. The full private transcript, exact read
provenance, confirmed pattern records, handle descriptions, and consumed budgets
remain in the tool-output artifact under `researchRecord`; the transcript
omission record points to that field. Provider errors, cancellation, budget
exhaustion, and malformed synthesis retain the same partial record and increment
`researchFailures`. Private token use is included in total run usage.

Admission, retained evidence, and model projection have distinct owners.
`research/admission.ts` checks findings, examples, and citations using the
shared tool contracts; `research/runner.ts` owns private search, reads, budgets,
and retained failure evidence. `research/model-projection.ts` projects a kit at
ordinary tool handoff, opening-handoff reconstruction, and child context. It
uses the existing identifier scrub for free text, preserves confirmed import
identities and exact source/CFC records, and leaves unused raw argument/result
schemas in artifacts. The scrub produces its changed positions in the same walk.
The omission writer and auditor share one provenance reader for tool and
host-supplied results. Recorded handoff history stays authoritative during
replay; reconstructed handoffs use the current projection. Pattern-search result
rendering remains a separate surface from the derived research kit.

Successful results and host-observed records remain intact in durable run state.
Context selection keeps the latest orientation and two latest answers in
chronological order. Saved unscoped kits are interpreted in one read boundary:
`focused-api` denotes an answer and implementation directions denote
orientation. Stored transcripts are not rewritten. Saved unscoped kits retain
their implementation admission contract; new calls use the two purposes above.

Interactive sessions commit the original user goal, selected research, the full
model-context CFC record, and the handle table atomically with resumable
history; the handle table follows whichever checkpoint is committed. A later
root task retains that goal alongside its current request and inherits those
findings as historical context, including after SQLite restart. It receives
current grants independently; earlier bindings are not automatically transferred
to a child. By default, a failed turn retains the previous checkpoint. The Loom
interactive host opts into `finalizeOnTurnLimit`: a failed provider call can
retain the last resumable checkpoint: a validated complete tool batch or
opening-research handoff with matching research, CFC state, and omission
provenance. A turn the person cancels always advances the checkpoint to its own
request plus that last complete batch, followed by a host notice that the turn
was stopped before it finished, so a following turn reads the request as
interrupted rather than answered. A session closed mid-turn saves nothing.
Unpaired work, including a tool call still running when the cancel lands, and
process interruptions do not advance the checkpoint; their evidence remains in
the audit trail.

`CfHarnessPromptLoop.runPrompt()` and `runTranscript()` accept an optional
`takeMessages(turn)` callback, which may return user message strings directly or
through a promise. The loop calls it before each root model request, including
the first, with the number of the model turn that will receive the messages. It
also checks before accepting a final text answer, structured result, or
`finish_task` ending when another model turn remains; pending messages keep the
run going within its existing turn budget. Each turn number is asked at most
once: an ending take replaces the next turn's start take, and messages arriving
between them wait for the following boundary. A call consumes the messages it
returns; the host must not return them again. Each string is appended verbatim
as an ordinary user message, after the prompt or previous turn's tool results,
and retained in resumable history and subsequent checkpoints. Delegated child
loops never receive the callback, and the loop never calls it after ending or
when no model request remains. Steering is refused when the prompt-slot binding
carries `valueDigest`, `slotDigest`, or `snapshotDigest`, because that binding
authorizes one exact prompt value.

Every run gets 32 root model turns unless its host names another budget. With a
budget of three turns or more, two turns before the last the host tells the
model how many remain, so it can finish rather than be cut off; a subagent's run
is told the same against its own budget. A run that has `submit_result` is told
to submit on the next turn; acceptance ends the run when it owes no piece output
and no pending steer continues it. `finalizeOnTurnLimit` instead reserves the
last root model turn for a partial answer with harness and native tools
disabled, warning in those terms, and records `budget_finalized` with a
`gave-up` task outcome. Provider failures, blank answers, and attempted final
tool calls remain failures. Root budgets include this final call; provider
retries and child budgets are separate. Generated budget notices remain in
events and durable run artifacts, but are excluded from returned transcripts and
interactive checkpoints so subsequent user turns receive a fresh budget. They
also state their turn-local scope for explicit artifact resume and opaque
provider context that may retain them. `CF_HARNESS_CHAT_ARTIFACT_ROOT` supplies
the Loom host's default durable run root, including for restored sessions
without their own artifact root.

Successful `assign_slug` calls also retain host-owned naming receipts: a slug
and the piece's complete reference, including its space. A completed turn that
names pieces replaces the session's naming checkpoint; unnamed intermediate
probes add nothing. A bare follow-up mints fresh tokens for those pieces through
the ordinary input-cell path. SQLite restart preserves the checkpoint; a failed
or canceled turn cannot replace it. Explicit attachments, including
`inputCells: []`, take precedence and, when that turn completes without naming a
piece, clear the earlier implicit target. Omitting `inputCells` retains it.
References stay host-side and input-cell space checks still apply.

SQLite checkpoints also retain the existing transcript-omissions record.
Restoration verifies every recorded result's unique identity before attaching
any host-only annotations; serialized model messages contain none of that
metadata. Results without a legacy omission record retain unknown omission
status, distinguishable from results known to have no omissions. SQLite schema
inspection and migration share an immediate transaction, so concurrent openers
cannot both migrate the same missing column.

Research reaches a child the way any other content does: as a handle. An
admitted kit is minted into the run's handle table as a research referent (a
`cfh:v:` token the result names under `researchHandle`), under the kit's own CFC
label. A parent that names the token in a delegation's `goal` or `context` seeds
it into the child's table together with the address entries the kit binds as
`inputs`, and nothing else about the research transfers: a child whose brief
names no research handle receives no findings. The child reads the findings with
`describe_handle`, which returns the kit, the patterns research confirmed, and
the handles it described — each marked `unavailable` when the child's table does
not hold its token — and the child's `run_pattern` can run a confirmed pattern
by id as the parent can. The parent's full CFC context carries forward whether
or not a handle is named.

Locally authored source artifacts record the research run ids that shaped them.
The pattern-index publication API has no research-association field, so this
provenance remains local.

`query_docs` remains accepted only as a CLI or persisted-policy input alias and
is normalized to `research` at the use boundary. Existing transcript and run
state bytes are not rewritten, and the model is never offered two competing
documentation tools.

### Running patterns against a Fabric space

This is the second half of [the model](#the-model-handles-and-patterns): the
agent sends a computation to the data rather than pulling the data into its own
context, and gets a handle to the result.

Three flags configure one trusted Fabric session, and all of them go together:

```bash
cd runtime/cf-harness
deno task run -- \
  --workspace /path/to/workspace \
  --fabric-api-url https://toolshed.example/ \
  --fabric-identity ~/.cf/agent.pkcs8 \
  --fabric-space my-space \
  --prompt "Deploy a pattern that doubles its input and report the result."
```

With all three present (`CF_HARNESS_FABRIC_API_URL`,
`CF_HARNESS_FABRIC_IDENTITY`, and `CF_HARNESS_FABRIC_SPACE` are the environment
fallbacks), the `run_pattern` tool joins the parent tool surface; with none, the
tool is absent and runs behave exactly as before; a partial set is a
configuration error naming the missing flags. The same holds under an explicit
allowlist: `--allow-tool run_pattern` without the three session flags is a
configuration error, and the tool is never offered to the model without a
session. For this API, `--fabric-space` accepts a space name or a `did:key`. For
a row address see [Delegated row runs](#delegated-row-runs). The flag
`--describe-capabilities` reports `runPattern` among its features. The `default`
and `pattern-author` profiles are offered the tool under the same gate and work
through the parent's session; the `browser`, `web_fetch`, and `web_search`
profiles never receive it.

`run_pattern` executes on the trusted host side — it never enters the sandbox,
whichever driver runs it. The session (a `PiecesController` against the deployed
API) is built lazily on the tool's first invocation; construction verifies the
configured space's authorization, and only a healthy session is cached for the
run. A session that fails to build surfaces as an ordinary tool-output error
rather than a run failure, and the next tool call retries the construction.

`--fabric-foreign-spaces` (`CF_HARNESS_FABRIC_FOREIGN_SPACES`) admits foreign
references with a JSON map from space DIDs to HTTP(S) origins, for example
`{"did:key:z6MkhaXgBZDvotDkL5257faiztiGiC2QtKLGpbnnEGta2doK":"https://foreign.example/"}`.
Names, credentials, paths, queries, and fragments are refused. The default
admits no foreign spaces; `{}` explicitly clears an environment default. The
session registers these host routes before returning to its callers and refuses
a route that conflicts with its own space or an established runtime route.
Against a deployment that publishes a memory URL, such as one behind a memory
router, a route to the deployment's own API origin or memory URL is the default
route, and a route to another deployment's origin is registered once the session
has read where that deployment serves Memory, from its `/api/meta`: a route
whose memory host cannot be read is refused as `foreign-host-unread`, and one
past the 64 origins a runtime keeps as `foreign-host-limit`. A refused route
makes the session fail to start, naming the reason. The same admission predicate
governs input-cell minting, `describe_handle`, and `run_pattern` link inputs.
Named piece attachments continue to resolve in the session's own space.

This is trusted startup configuration, unavailable to model tool arguments and
console task bodies. Reads use the session's configured identity and existing
access rights. Admission supplies neither a read-only authority nor
declassification: foreign reads retain their confidentiality and integrity
labels, and derived results pass through the ordinary CFC release checks.

Three further flags set the session runtime's CFC dials, and each needs the
three session flags present. `--fabric-cfc-enforcement-mode`
(`CF_HARNESS_FABRIC_CFC_ENFORCEMENT_MODE`) accepts `enforce-explicit` or
`enforce-strict`; the session's runtime preset already pins `enforce-strict`, so
stating the dial either restates that rung or lowers the session to
`enforce-explicit`. Under `enforce-strict`, a pattern whose writes carry
confidentiality its target's declared policy does not admit has its commit
refused. `--fabric-cfc-flow-labels` (`CF_HARNESS_FABRIC_CFC_FLOW_LABELS`)
accepts `off`, `observe`, or `persist`; `persist` stamps the derived flow labels
onto everything a pattern's transaction writes, which is what makes a labeled
read visible to that refusal. `--fabric-cfc-posture`
(`CF_HARNESS_FABRIC_CFC_POSTURE`) accepts `max-enforcement` and opts the
session's runtime into the named CFC posture bundle
(`MAX_ENFORCEMENT_CFC_OPTIONS` in the runner's presets): every staged
enforcement dial on, the standard prompt-caveat policy loaded, and public-only
ceilings on the network-fetch sinks (the llm sinks carry no ceiling and are
ungoverned by the posture, pending a boundary-scoped admission mechanism). The
two per-dial flags still apply over the bundle, so
`--fabric-cfc-posture max-enforcement
--fabric-cfc-enforcement-mode enforce-strict`
is the full-strictness configuration. These dials govern the fabric session's
runtime only — `--cfc-enforcement-mode` remains the harness's own dial for tool
policy and the sandbox. The two are set independently up to one tie, which fires
only where the session outranks what the harness dial would otherwise resolve.
Both default to `enforce-strict`, so a run that states neither has no tie to
settle and records source `default`. Where something weaker reaches the harness
dial — an inherited mode, or one a run manifest names — a session at
`enforce-strict` carries it up, recorded as source `fabric-session`. A harness
dial stated weaker than the session refuses startup naming both flags. A resume
has no such tie to settle: the recorded mode stands, and a session that would
raise the harness dial above it refuses the resume. Nothing else about the two
families is derived; `--fabric-cfc-posture` sets the flow-label dial, not the
enforcement mode.

A run states both postures rather than leaving them to be inferred: the resolved
fabric-session posture — each dial's value and whether the operator configured
it, the named posture bundle supplied it, or the preset's default stood — is
recorded as `fabricSessionCfc` in `run-state.json` and the run report (with the
selected bundle, when there is one, as its `posture` field), and the operator
summary prints it beside the harness's own `cfcMode`.

The session's runtime can also run under a read ceiling: a flat list of
confidentiality clauses (the same shape a pattern's `db.query` takes as
`maxConfidentiality`) that bounds cell payload reads and every `db.query` the
run issues. Cell and direct transaction reads withhold values whose stored
labels exceed the ceiling, including labeled descendants of an object. The
refusal contains no payload or label atoms; `onExceed: "skip"` applies only to
query rows. Ordinary cell reads require concrete ceiling clauses: database-owner
and current-principal placeholders resolve at the SQLite query boundary and have
no such binding on a persisted cell. Shared queries materialize under their
declared query contract independently of the reader's runtime ceiling. Their
result array carries the join of all row labels, including rows skipped by that
contract, so a reader outside that label cannot observe values, membership, or
row count. An aggregate is withheld as a whole; it cannot be filtered after
contributing rows have been combined. Session-scoped queries (`PerSession<>`,
`scope: "session"`, or `.asScope("session")`) instead meet the runtime ceiling
with the query's own ceiling before materialization, preserving query-level
`fail` and `skip`. The ceiling comes from the `--max-confidentiality` flag (a
JSON array), from `cfc.maxConfidentiality` in the run manifest (with
`cfc.onExceed`, `fail` or `skip`, as the default for a query that says nothing),
or from both, met — and `onExceed` meets toward `fail`, so neither source can
turn the other's refusal into a release. An empty list is refused rather than
read as no ceiling, a malformed one refuses the manifest rather than being
dropped, and either source without a fabric session is refused, since a ceiling
with nothing bounding reads would read as working all run. Absent both, the
session reads unbounded — the owner's whole view. The effective ceiling, with
its source, is recorded in `fabricSessionCfc` as `readMaxConfidentiality`, so a
resume under another (or none) is refused like any other moved dial, and a
resume handed a manifest declaring another ceiling is refused too; the session
factory refuses a session whose runtime is not bounded as configured; the
manifest's declaration is projected into the policy snapshot and every
invocation context for the audit; and the operator summary prints the ceiling
beside the other session dials. A delegated child runs on its parent's session
and records the parent's ceiling as its own. The delegation manifest records
that inheritance without copying private label atoms into model context. A held
reference conveys no exception: resolving its payload runs through the same cell
read guard. AUD-23 checks the inheritance record against both parent and child
runtime records. The ceiling bounds the session on either server-execution arm:
a session's own runtime reads under it, and under server execution the session
declares it to the space server, whose runtime reads under it for every run
served as that session — a server too old to record a session's ceiling is
refused rather than trusted to bound anything.

Beside the ceiling, a run may carry an observation policy that admits caveat
kinds (CFC §18.3): `--admit-caveat-kinds`, a JSON array of caveat kind URIs,
given only with `--max-confidentiality`. A Loom retrieval row or a command's
answer reaches the model when each of its clauses fits the ceiling or is made up
of caveats alone, one of them of a listed kind, whatever that caveat's source. A
clause that also offers a principal answers to the ceiling alone, and one
bearing the read-failed marker stays withheld. The caveat stays on the label:
admission is not discharge.

The policy admits no account data. A session of agent browsing labels the
person's state on a site
`anyOf(User(<person>), web-account-data{<person>,
<site>})`, so a ceiling that
names that person as a `User` principal admits it by its `User` alternative. A
clause of the `web-account-data{<person>, <site>}` resource alone has no such
alternative and answers to the ceiling like any other clause, so that ceiling
withholds it.

The harness's other measurements against the ceiling apply the same policy: a
browser host's page, a frame `view_image` loads, an image review's parent
context and the child's reply, and a child's return referent. Each admitted
value keeps its caveat on the label it carries on (the page's result label, the
frame's `sourceLabel`, the referent's label joined into the browser session's).
The policy changes nothing the session's runtime reads, since cells and queries
are bounded by the ceiling alone. A run manifest's ceiling and a loom
read-ceiling record admit nothing beside their clauses, so meeting either leaves
no kind admitted. The kinds are recorded in `fabricSessionCfc` as
`readCaveatKinds`; a resume under other kinds, or none, is refused like one
under another ceiling, and a delegated child runs under its parent's policy.
What a tool call may do does not depend on the policy: its effect and the task's
prompt-slot binding decide that, so external deliveries, unknown effects and
writes into no declared sink still need a direct command under the enforce modes
(a write into a declared sink is described under `run_command`).

The tool takes `sourceText` (inline pattern source, at most 256 KiB — an
over-cap source is a structured tool error), an optional `inputs` object, and an
optional `resultSchema`. An `inputs` string value that is a whole-string
LLM-friendly link (`/of:fid1:.../path`) is passed to the pattern as a live cell
reference; everything else passes through as plain JSON. A link that resolves
into a foreign space absent from the operator's admission map is refused with a
structured error before anything is created, and an input whose value does not
match the compiled pattern's argument schema for its key is refused the same way
— named after the offending key, with no piece persisted. What supplies the
value does not change that question: a live cell is measured by what it
currently holds, and a plain JSON value by itself. So is an input the pattern's
argument schema does not declare at all, listing the names the pattern does
declare: a misnamed input is the mismatch a shape check cannot see, since the
pattern then runs with that argument undefined and renders a complete page
holding no values. Only a pattern whose argument schema names its properties,
and does not admit further ones, is measured that way — an
`additionalProperties` that is `true`, or that is a schema describing what an
undeclared key may hold, admits undeclared inputs by name. What such an input's
value is measured against is whatever that `additionalProperties` states:
against the schema when it is one, since admitting a key says what the key may
hold rather than exempting it from being checked, and against nothing when it is
`true`, which declares the argument open and states no shape any value could
miss.

An input value carrying a sealed opaque link is refused before anything is
created too, at the top level or nested anywhere inside a plain-JSON value, and
the refusal names the path it was found at. The seal is the reserved
`opaque:<handle-id>` target string a `resultSchema` sanitization leaves at a
position it seals — optionally followed by `#` and a JSON pointer — and it is
refused wherever it appears: as the `@link` of an object, whatever else that
object carries alongside it, and as a bare string value a model lifted out of
that wrapper. A seal is a redaction rather than an address: it marks a position
an earlier result withheld, and it names nothing any reader resolves, so storing
one would leave a dead literal where the pattern declared a live reference. The
reference for that same data is the `cfh:a:` handle token, or the LLM-friendly
link it stands for, passed as the input's own whole string value — which is what
the refusal tells the model to do instead. The deployed piece is unregistered by
default — it never appears in the space's piece list — and always detached: no
origin is recorded, because model-authored source starts detached under the
piece source-lifecycle spec. Run→piece provenance is carried by the run's
persisted artifacts instead — run-state and the tool-output artifact record the
`pieceId`. When the run's abort signal fires after the piece exists — while the
tool is waiting for the pattern to settle — the tool stops the created piece and
returns a structured `cancelled` error; the signal is the only cancellation
source — there is no timeout.

Naming is a separate operation. `assign_slug` takes a handle token referring to
a piece — a `run_pattern` `resultRef`, or any granted or discovered piece
reference — and a `slug`, the named address the piece is reachable at, in the
same lowercase-hyphen form every fabric slug uses. It registers the piece in the
space's piece list through the default pattern and then points the slug at it,
the same two steps `cf piece new` performs. Keeping the two tools apart is
deliberate: whether a piece deserves a public name is a decision the caller can
make later, about any piece it can reference, and revise by naming a replacement
under a fresh slug — and the operation discloses nothing, since the slug is the
caller's own word and the address behind the token stays trusted-side. The token
must name a piece itself, in the run's own space: a position inside one, a
reference into another space, and a document with no pattern identity are each
refused with a structured error.

The slug is validated, then checked for availability, before anything is
written, so an unusable slug is a structured error that changes nothing. A slug
already naming another piece is never repointed: the tool appends a counter —
`-2`, `-3`, and so on — to the requested word until it reaches a free name, or
one already naming this piece, and the receipt's `slug` carries the name
assigned, which is where the model reads the address it got. A requested word so
long that no counter fits under the slug length limit is the one collision that
is refused. The availability question fails closed: a slug is free only on the
outcomes that say nothing is there — no document, a malformed one, one that is
not a piece, one carrying no piece id. A slug that resolves into a piece rather
than to one names a collection, and is passed over the way a taken name is: it
is an address a person opens. Any other failure refuses the call saying the
availability could not be established, because reporting a storage error as a
free name would write over whatever is there. That check is what stops a caller
from taking over a name a person already opens, and it is the narrower of the
two rules in play: the assignment underneath refuses a name pointing anywhere at
all, while this one competes only with pieces and collections, so a name whose
document holds no usable redirect is free here and not there. The check's answer
is carried into the write as the state to take the name from, not forced past
the wider rule — forcing would spend the claim the assignment makes, and two
calls that both read a name as free would both take it. Carried in, the write
judges this rule against what it lands on, so a name bound between the check and
the write is passed over there instead, and the call moves on to the next
counter. A slug that already points at the very piece the token names answers
`ok`: the request is already true. Repointing an address is not something
`assign_slug` does; the runtime has no primitive for releasing a slug, so
neither does the harness. `assign_slug` sets the address, not the title: what
the piece list displays is the pattern's own `NAME` result, so a pattern that
wants a title sets `NAME` in its source.

An invocation rejected by the retained-pattern preflight returns before opening
Fabric or compiling, so it persists nothing. A `run_pattern` invocation that
creates a piece persists it in the configured space, named or not. A cancelled
run stops its piece, but no piece is ever deleted, and each piece's
source-history revision is a storage-retention root the piece list does not
reveal. Naming changes only whether a piece is findable, never whether it is
retained: an unnamed piece is exactly as durable as a named one, and naming
makes a retained piece visible to the tooling that could otherwise not see it.
Tooling that enumerates a space's contents from the piece list must not assume
the list is exhaustive, and there is no garbage collection for these pieces yet.

A successful run returns `{ status: "ok", resultRef }` to the model, where
`resultRef` is the canonical LLM-friendly link to the piece's result cell, plus
the schema-sanitized `value` (with `linkedStringCount`) when `resultSchema` was
given. `resultSchema` is how a caller reads what the pattern computed: without
one there is no `value` at all, and with one the inert positions the schema
models — numbers, booleans, `enum` and `const` strings — come back as
themselves, while unconstrained strings and anything unmodeled are withheld as
text and come back as the ADDRESS of the withheld position — the result
reference plus the sealed path, which the outbound swap renders as a `cfh:a:`
token. A run_pattern result is fabric-backed by construction, so every position
the schema cannot release still names a place: `describe_handle` answers its
shape, and a later `run_pattern` wires it by reference, following whatever links
sit on the path. (`linkedStringCount` still counts the string positions withheld
as text.) A sealed `opaque:` link an author declared in the schema, or one
lifted out of another output, is not this run's to address and passes through —
and remains refused as an input. The result is measured as it arrived: the
framework's own result keys (`$NAME`, `$UI` and the other rendering variants)
are named to the sanitizer as reserved, so a schema describing only the computed
fields does not have to declare them and does not lose its numbers to the
whole-object seal an unmodeled key would otherwise cause. Reserved only excuses
a key from the unmodeled-key rules: one the schema does model — through a `$ref`
or a combinator branch as readily as at the top level — is measured against what
the schema says about it and kept, and one it does not model is dropped rather
than shown. The ordinary outbound swap turns `resultRef` (and any link strings
inside `value`) into `cfh:a:` tokens at the model boundary, and the ordinary
inbound swap resolves such a token passed back through `inputs`; the tool itself
carries no handle code. The persisted tool-output artifact keeps the raw
reference, the raw result value, and the `pieceId` — a bare fabric identifier
the handle boundary never swaps, so it stays out of the model-facing rendering.

`outputConcerns` is what the run's own outputs say about the reads behind them,
and it is a DISCLOSURE rather than a refusal: the run succeeded, the piece
stands, and this is the reason to look at it. A composed reader exposes its
failure and its emptiness as outputs — an `errorMessage` beside its `rows` — and
a pattern composing it is free to pass neither on, which is how a run answers
`ok` over a result whose every figure is zero. So every pattern the run
materialized is read where it stands, the run's own root included, and each
output reporting a failure (a non-empty `error` or `errorMessage`, or any string
carrying the `sqlite:` prefix the runtime writes its own SQLite failures under)
or holding no rows (an empty list), or declaring `pending: true`, is named: the
output's key, the identity of the pattern that produced it — which for a
composed one is the id its own `cf:pattern:` import addresses — and fixed text
saying what to do about it. Absent when there is nothing to say, and one entry
per pattern, output and kind however many times a pattern was materialized.
Policy-refused results omit pending concerns because a refusal calls for no
reread.

Two bounds decide what a concern may be read from, and both fail closed. Only an
output the pattern's own schema DECLARES at its top level is read: a property
name is a channel, a name computed from what a pattern read would publish that
data through the name, and nothing here goes through a release measurement,
while a declared name is a constant of the source the model composed. And an
emptiness concern is read only off a result declaring a read — an error branch
or a `pending` flag — whose captured `pending` value is not true. An empty list
is an ordinary shape for a result to hold, and calling every one of them a read
that returned nothing would say "no rows" about a selection nobody has made yet.
A true `pending` flag produces its own concern instead. A failure is read off
any result, since a string reporting one is not an ordinary shape.

So the report UNDER-reports rather than over-reports, and is best-effort by
construction. An output reached through a `$ref` or a combinator is not read, a
nested one is not read, an instance the recorder's bounded buffer has evicted is
not read, and an instance that will not read back is dropped while the rest of
the report stands. Each of those costs a reason to look at something; none of
them reports something that is not there, which is the direction to fail in for
a disclosure sitting beside a result the run already returned.

A result declaring `pending: true` carries a `pending` concern instead of an
emptiness concern. Its captured zeros and empty lists are not data. The root's
exact returned snapshot is checked even when the runtime has no instantiation
recorder or the read settles before the composed-output scan. A failure is
reported alongside pending either way. Pass the held result reference as an
`inputs` entry to a minimal unnamed reader pattern through `run_pattern`, with a
`resultSchema` for any counts to describe, before describing counts or naming
the page; a replacement page is not needed to receive the outstanding reply. A
settled, error-free empty filtered result should be checked against the same
source without the uncertain predicate, and both counts and the filter
presented. All value reads use the ordinary release boundary.

The failure's own TEXT does not travel in the result. A concern names what the
model already holds: it wrote the composition, and a composed instance's outputs
went through no release measurement, so the text is treated as every other
thrown message this tool withholds is. What a model does with a named output is
expose it under its own result schema and render it, where the release boundary
measures it like any other value.

The text is kept in the artifact's `rawCauseMessage`, on the terms that field
already states for thrown text: a composed instance is not something the model
can address, so an operator reading the run back has nothing else to debug from,
and the text cannot be recovered any other way. Each line names the same
position the model was told about, so the two reports line up. That artifact is
no stronger a boundary than the field it rides in — its root is readable through
`bash`, as that field's own documentation records, and CT-2117 carries the
structural fix — so what the sentence above claims is about the result rather
than about the machine.

What the answer's values may carry is measured against the ceiling a model's
context has, which admits nothing: a model's context is outside every space, so
no confidentiality clause names an audience it belongs to. The reference is not
measured, because it is not a disclosure. `resultRef` names the result without
carrying it, and an agent holding one can wire it into a later run, hand it to a
child, or publish it under a slug without ever reading it — the
[CFC integration profile](../../docs/specs/agent-harness/02-cfc-integration.md)
states this as AH-CFC-18. So a run that asks for no `resultSchema` gets
`resultRef` whatever labels its result carries. Every captured success also fits
host-computed `pending` and `hasError` booleans against the same ceiling, using
the declared top-level pending and failure observations in that capture. No
status fields yields two false flags; these are snapshot observations, not proof
that every nested dependency is healthy. A refused host-only status fit silently
omits both flags; a release `policyRefusal` is reserved for a model-supplied
`resultSchema`. Compile, error, and cancellation outputs keep their own status.
The measurement reads the result through a transaction — the result document and
every computed cell it links to — and fits that transaction's consumed join to
the ceiling. Under an enforcing mode a clause outside it withholds `value`, and
the answer is still `{ status: "ok", resultRef }`: `valueError` states the
refusal as an instruction, and `policyRefusal` carries it as data — the gates
and sinks that refused, the offending atoms (a structured atom is counted rather
than named, since it can carry the principal that introduced it), the keys of
this call's own `inputs` whose values carried those atoms in, and whether
dropping those keys is the whole remedy (`complete`), narrows the flow
(`partial`), or reaches none of it (`none`). An input is attributed by the
label-map entry the refused read consumed, so a link addressing a labeled field
of a document is named for that entry whether the read landed on the field or on
the document root. The refusal's reason names labels and documents, so it stays
in the artifact's `rawCauseMessage` and out of the model-facing text. At
`disabled` and `observe` nothing withholds: the values go out, and the same
measurement is recorded on the artifact as `releaseObservation`, so an operator
staging the ladder can size what raising it would withhold. The measurement
applies no exchange-rule rewriting, so a clause a policy evaluation would have
discharged is withheld here.

Whichever way it went, the measurement is also a decision in the run's
`policy-trace.json`, in the same record every tool-policy decision is written
as: `cfc_release_allowed` where the ceiling admitted the values,
`cfc_release_observed` where a rung below enforcement measured a refusal it did
not act on, `cfc_release_withheld` where it did, and `cfc_commit_refused` for
the other boundary, a commit the runner refused. Each states its own outcome:
`allowed`, `warned`, `withheld`, and `denied` in that order, counted in the
trace's `decisionCounts` under those names. `withheld` is its own outcome
because the call ran and answered with the reference to the result whose values
were held back; `denied` names a call that did not run, which is what a refused
commit is. The decision carries a `release` record — the boundary, the sink and
ceiling the flow was fitted against, and the refusal with its attribution —
beside the reference to the tool output it decided about. It is appended AFTER
the allow-side decision for the same call, because that decision answers whether
the call may run and is recorded before it does; a boundary that refuses inside
the call cannot appear there at all. Host-initiated status fits also record a
release decision. Nothing of this reaches the model: requested-value refusals
reach it as `valueError` and `policyRefusal`; a host-only status refusal stays
in the trace.

A result that settles to nothing names its cause when one was observed: when the
settled result fails the declared `resultSchema` or holds no fields of its own
beyond the framework keys, the tool consults what the session's runtime reported
during that invocation's settle window. An action error attributed to the
created piece names the failing computation; a convergence-budget episode whose
deferred-action labels name this pattern's module identity names the other
observed shape, which a reactive cycle, a non-idempotent computation, and a
policy-refused commit all produce. The refusal reason itself has no channel of
its own, so the message names the shapes rather than claiming to know which one
happened, and the failing computation's own text is withheld from model context
— a computation over data the model cannot read may carry that data in what it
throws — while the run artifact keeps it. An empty result with no observed cause
still reports ok, since silence is not evidence of failure.

`assign_slug` checks the current piece before registration: a declared pending
read or an unestablished UI refuses naming with a fixed diagnostic. Data-only
probes stay unnamed. UI presence is a structural check; it does not attest to
rendered correctness or release any content. These checks share the output
concern reader and the runtime's UI schema. Unexpected pattern, result, or UI
read failures retain their cause in the run's failure record and stop the call
before registration or naming.

A successful `assign_slug` returns `{ slug }` — the name assigned, which is the
requested word or that word with a counter — plus `url` when the harness can
compose one honestly, to the model. Its on-disk tool-output artifact also
records `pieceId`, the slug's actual target. Join that field to the `pieceId` in
a `run_pattern` artifact, across the run family's directories when a child
created the piece. That attempt's `outputId` identifies the source artifact, and
its `patternPublication.patternId` records the exact index identity it queued. A
later probe has its own piece and attempt; `revise_piece` does not publish and
does not change the original publication record. A missing publication report
means that attempt queued nothing, and `status: "queued"` records intent rather
than index acceptance. This join needs no source hashing or live index lookup.

The URL is the session's API URL, the space's DID, and the slug, which is the
address the shell opens. A session configured by a space's legacy name gets the
URL of the DID that name resolves to. The prompt loop strips `pieceId` and `url`
from what the model is shown, because both carry fabric identifiers, and records
those omissions; the console reads the URL from the persisted output. Nothing in
the remaining output is swapped for a handle token, because the slug is the
model's own word. Its error `message`, which can carry a DID from an
authorization failure, is scrubbed for bare fabric identifiers like the other
free-text fields. Compiler diagnostics come back as
`{ status: "compile-error", message }` so the model can iterate on the source;
bare fabric identifiers a diagnostic can embed (compiler-generated `fid1:`
module roots, DIDs, `data:` URIs) are replaced with a `[fabric-id]` placeholder
in the model-facing message, while the persisted artifact keeps the raw text.

Only the newest such diagnostic is carried at full length. When a `run_pattern`
result arrives, every earlier failed `run_pattern` result in that loop's
transcript has its `message` replaced with a one-line summary naming the
attempt, the status, how many errors the diagnostic reports and what they say —
or the message's first line, where it reports no compiler error — and the tool
output holding the full text; the summary is marked with `messageCollapsed` and
the length it replaced. The newest failure is what the model writes its next
source against, and the ones before it are re-read on every remaining turn
without being acted on. Every other field of the result, a policy refusal among
them, is left as it stands, as is a diagnostic already shorter than its own
summary. The rewrite happens in the transcript itself, so the persisted
transcript records the context the model was given, and the tool-output
artifacts keep every diagnostic in full.

The source those attempts carried is collapsed on the same terms. A
`run_pattern` call arriving in the transcript replaces the `sourceText` of every
earlier `run_pattern` call with a marker naming the attempt, how long its source
ran, and the tool output holding it — the loop edits against the source it wrote
last, and the drafts before it are re-sent whole on every remaining turn. Each
call's source is written to `tool-outputs` under that call's own `outputId` as
it runs, so the marker names an artifact that exists; a call whose result
reported no `outputId`, one naming a `patternId` rather than source, and one
whose source is shorter than the marker are all left as they stand, along with
every other argument of a call that is collapsed.

What a tool result may weigh in model context is bounded per tool. A `bash` or
`run_skill_script` stream keeps 60,000 characters of head and 20,000 of tail; a
`read_file` result keeps 8,000 and 2,000, because a file is read for a passage
and the whole document would otherwise sit in context for every later turn.
Either way the omitted middle is replaced by a marker counting the characters
dropped and naming the tool output that holds the whole text, the result carries
the original length beside the truncated field, and the artifact is written
before the bound is applied.

Every persisted tool result also has an entry in `transcript-omissions.json`.
That sibling record names the transcript step, output id, omission rule, full
tool-output artifact path, and JSON pointer; it never copies the withheld
content. The rule vocabulary is `artifact-only`, `bare-fabric-identifier-scrub`,
`model-context-truncation`, `observation-denied`, and
`superseded-run-pattern-diagnostic-collapse`. The console joins those locations
to the full `tool-outputs/*.json` files only for retrospective display. CFC
denials remain fixed redaction markers and scrubbed bare Fabric identifiers
remain `[fabric-id]`, never their withheld values. This reader-side join does
not change `transcript.json`, provider requests, resume, or replay. Runs created
before the sibling record existed are labeled as unrecorded rather than
reconstructed by guesswork.

Superseded `run_pattern` source collapse is not a tool-result omission and is
therefore outside this record: it replaces an earlier assistant tool-call
argument. Its transcript marker says which run-pattern-source sidecar retains
the draft, and the Timeline labels the marker “source replaced by a later
attempt” rather than presenting it as the original input.

Interactive chat stdio transport:

```bash
cd runtime/cf-harness
deno run -A src/interactive-chat-stdio.ts \
  --chat-session-db /tmp/cf-harness-chat.sqlite
```

The stdio transport reads one interactive chat request envelope per line from
stdin and writes response/event envelopes as newline-delimited JSON. Pass
`--chat-session-db` or set `CF_HARNESS_CHAT_SESSION_DB` to persist sessions,
turn records, and replayable events across process restarts. One process holds a
session database for as long as it runs: a second process pointed at the same
database is refused at startup rather than recovering over the turns the first
is still running. The refusal is one JSON line on stderr —
`{"kind":"cf-harness.store-held","version":1,"store":<resolved path>,"holder":{"instanceId","pid","heldSince"}|null}`
— followed by the error's message, with nothing written to stdout and exit
status 1. A database whose holder has exited is taken over, and the turns it
left unfinished are settled as interrupted. Pass `--chat-max-in-memory-events`
or set `CF_HARNESS_CHAT_MAX_IN_MEMORY_EVENTS` to bound the transport's in-memory
event cache while keeping durable replay available through SQLite.

Both this entrypoint and the strict Loom host's `interactive` subcommand accept
`--fabric-api-url`, `--fabric-identity`, and `--fabric-space`, with defaults
from `CF_HARNESS_FABRIC_API_URL`, `CF_HARNESS_FABRIC_IDENTITY`, and
`CF_HARNESS_FABRIC_SPACE`. Explicit flags override the environment; relative
identity paths resolve against the host process's working directory. All three
values form one binding, and partial or invalid configuration fails before the
service starts. Without that binding the service has no Fabric session.

The interactive service owns the Fabric runtimes created for its chat sessions.
Completed turns keep their runtimes until the session closes. Closing an active
session aborts its turn and releases its runtimes after the turn unwinds;
`waitForIdle()` includes that cleanup. `releaseFabricRuntimes()` waits for idle
and then releases every session's runtimes while leaving the sessions open, so a
host shutting down frees them without recording the sessions as closed: the
console does, on SIGINT or SIGTERM, and the stdio host does at the end of its
input, for a service it created. A runtime that fails to release does not stop
the others, and the failures are thrown once every release has settled.
Persisted pieces can reopen in a later session. Library callers supplying an
existing engine retain ownership of it.

These entrypoints share the batch CLI's CFC session options:
`--fabric-cfc-enforcement-mode`, `--fabric-cfc-flow-labels`,
`--fabric-cfc-posture`, and `--max-confidentiality`, including their validation
and runtime defaults. The Fabric identity stays on the host. Per-turn
`inputCells` supply held handles in that space; a model cannot configure the
session or turn a raw Pattern Instance reference into a held token. See
[Durable Loom authoring](docs/LOOM_AUTHORING.md) for the separate host grant
required to collect those tokens into a Loom.

Initial prompt image attachments:

```bash
cd runtime/cf-harness
deno task run -- \
  --workspace /path/to/workspace \
  --gateway-auth-mode none \
  --image captures/example.png \
  --prompt "Describe the attached capture image and summarize useful next steps."
```

`--image` is repeatable and accepts `png`, `jpeg`, `gif`, and `webp` files
inside the workspace. Relative image paths are resolved from `--workspace`. The
transcript retains only image metadata (`hostPath`, media type, byte count,
digest); base64 pixels are materialized only for the gateway request.

Explicit skill preload:

```bash
deno task run -- \
  --workspace /path/to/common-fabric-2 \
  --gateway-auth-mode none \
  --skills-root labs/skills \
  --skill pattern-dev \
  --skill pattern-implement \
  --prompt "Build this pattern."
```

Sandbox rootfs override, for a rootfs with the tools a run needs:

```bash
deno task run -- \
  --workspace /path/to/common-fabric-2 \
  --gateway-auth-mode none \
  --sandbox-rootfs /path/to/deno2-rootfs \
  --prompt "Run deno task cf --help and report whether it works."
```

Use this for Deno 2 / Common Fabric CLI validation while keeping the mounted
workspace as the source of truth for Labs and Loom code. Run reports include the
rootfs as the `image` of the capability snapshot.

Loom-backed batch runs may also pass a retained manifest:

```bash
deno task run -- \
  --workspace /path/to/workspace \
  --gateway-auth-mode none \
  --run-manifest /path/to/loom-run-manifest.json \
  --prompt "Handle this Loom wish."
```

Batch runs can require the agent to produce a schema-validated JSON sidecar
before the CLI exits successfully. `--result-json-path` remains the harness
metadata output; `--structured-result-path` is the agent-authored JSON file to
validate:

```bash
deno task run -- \
  --workspace /path/to/workspace \
  --gateway-auth-mode none \
  --output-mode batch \
  --result-json-path /tmp/cf-harness-result.json \
  --structured-result-path capture.results.json \
  --structured-result-schema-file /path/to/result.schema.json \
  --prompt "Write capture.results.json with the requested structured result."
```

A run configured with a schema is offered `submit_result`, and its system prompt
asks for the result through it: the model passes the whole value as `result`,
the harness validates it against the schema, and the host writes it to the
structured-result path. A refused value comes back as `invalid_result` with the
reason, and the model corrects it and submits again. An accepted value is the
run's return: once any required piece output is satisfied, the run completes
after the turn that submitted it, and the words the model wrote beside the call,
if any, are its final answer. With `takeMessages` and a model turn remaining, a
pending user message continues the run instead. A later valid submission
replaces the earlier result. A turn with neither words nor a tool call gets one
host notice asking for the submission when a turn that still offers tools
follows it; a second such turn, or one with no such turn after it, fails the
run. A turn with words and no tool call, in a run that offers `submit_result`
and holds no result (no file at the path, where an accepted submission is
written), gets one host notice of its own when a turn that still offers tools
follows it: it says a structured result is required and none has been accepted,
and asks the model to submit its last message if that is its answer and
otherwise to finish the task and then submit. A run that still owes an
`assign_slug` gets the piece-output notice for that turn instead, and that turn
does not end it. A pending `takeMessages` message answers the turn in place of
the notice. Otherwise that turn ends the run, as does a second such turn after
the notice, and the post-run validation then reads no structured result. The
blank-turn and result notices are each given at most once per prompt-loop
invocation, independently of each other, so the two add at most two turns, and
both count against the run's model-turn budget. A notice is fixed host text that
repeats nothing the run read and records no observation, so it leaves the run's
CFC labels as they were; it is turn-local, so a continuation's history leaves it
out. A child run is never offered `submit_result` and never gets this notice.
This is the way that works under every enforcement mode and prompt-slot role —
under `enforce-strict`, a run whose prompt is bound as `context` or `quote` is
refused `bash`, `edit_file`, and `write_file`, and so cannot write the file
itself. A run that does hold such a tool may still write the file directly; both
ways end at the same path. With `--allow-tool`, name `submit_result` alongside
the run's other tools. The schema and host path are retained in run state, so a
resumed root run keeps the same result contract without repeating the
command-line flags; a conflicting restatement is refused.

The system prompt includes the complete result schema for both batch and
operator runs, whether the result is submitted through the tool or written to
the file. Object schemas are closed by default, including nested objects: a
result includes only properties the schema declares unless that schema allows
additional properties explicitly.

The structured result path must stay inside the workspace. The schema may be
provided inline with `--structured-result-schema` or read from
`--structured-result-schema-file`. After the run, cf-harness reads the sidecar,
validates it with the same JSON Schema validation primitives used by subagent
`returnSchema`, records `structured_result` in the batch metadata, and exits
nonzero when the file is missing, invalid JSON, or schema-invalid. Its
`validation_error` says which: a missing file reads as no structured result
submitted, and a schema-invalid one names the field and the reason.

When constraining the parent tool surface to `delegate_task`, authorize the
child profile separately so the delegation policy transition is explicit:

```bash
deno task run -- \
  --workspace /path/to/workspace \
  --gateway-auth-mode none \
  --allow-tool delegate_task \
  --allow-subagent-profile default \
  --prompt "Delegate a focused inspection and summarize the result."
```

The `delegate_task` descriptor a run offers lists only the profiles the run
allows. A delegation to another profile is refused, and recorded among the run's
failures as `subagent_profile_not_allowed`; the model reads the refusal and the
run goes on, so that kind is never the run's `primaryFailure`.

The `image-review` profile takes an ordered list of `imageOutputIds` from
earlier `view_image` calls in the same run. Each ID names the exact pixels
released by the sandbox and attached to the author's turn. Give the child a goal
describing those frames and optional author-visible supporting text in
`context`. It receives them on its first turn, has no tools and returns prose in
`subagent.summary`. The harness checks the author's context against its
configured read ceiling, with what its observation policy admits beside it,
before sending the frames, and the child's confidentiality against the author's
prior observations and that same bound before releasing the reply. An opaque or
truncated image read supplies no frame. An image shown without a CFC receipt in
observe or disabled mode is ineligible. The default profile still accepts a
caller's `returnSchema` for closed choices such as focus and frame.

The browser profile is the only path to the `browser` tool. The tool drives the
host `agent-browser` CLI one structured action per call, while the parent still
receives only the normal sanitized subagent result. Together with the profile's
allowlisted host skill scripts below, it is the whole of the harness's host
execution surface. Browser/page output is treated as untrusted child-local data;
with a `returnSchema`, parent-visible free-form strings are replaced by opaque
links while raw observations stay in child artifacts. The browser child can read
workspace files but does not receive `edit_file` or `write_file`, so it should
return findings through the structured return channel rather than by writing
browser observations into the workspace.

When the parent run has a skill registry, the browser profile activates the
`agent-browser` skill in the child run, exposes `read_skill_resource`, and
allows these exact skill scripts through `run_skill_script`:
`agent-browser:scripts/form-automation.sh`,
`agent-browser:scripts/capture-workflow.sh`. Those browser-profile scripts run
through host execution because they need the host `agent-browser` CLI. They
still use the normal skill-script safeguards: activated skill, run-start
registry snapshot, exact script allowlist, digest/size match, and provenance
artifacts.

The `browser` tool's input is typed rather than shell-shaped, so anything
outside its action vocabulary is unrepresentable rather than denied: `open` for
HTTP(S) URLs, `snapshot`, `get title/url/text`, read-only `console` / `errors`
inspection, bounded `wait`, and ref-based `fill`, `type`, `select`, `check`,
`click`, and `press`. The harness attaches every action to the run's Browser
Access lease itself and refuses actions when the lease is absent, expired, or
malformed — the CDP endpoint never crosses the model boundary in either
direction, so the child can neither point the browser elsewhere nor learn the
host's topology, and a bare browser launch that would race the host's live
browser profile has no verb to arrive through.

The browser is where [the model](#the-model-handles-and-patterns) meets a
surface that genuinely needs a value: a form field has to receive text. So a
field that takes a value has a sibling that takes a handle: `valueHandle` for
`fill`, `type`, and `select`, and `urlHandle` for `open`. The handle is resolved
trusted-side at the moment of use, so the model composes the action while
holding only a reference and the value never enters the conversation. A
value-bearing field and its handle sibling are alternatives — set together, the
call is refused rather than one winning silently.

Two checks stand between a handle and a materialized value, and both refuse by
default. The reference must be one the run actually holds: the inbound swap
rewrites a handle token into an address before a tool sees it, so an expanded
token and an address the model composed are indistinguishable by then, and only
membership in the run's handle table tells them apart. And the destination must
be allowlisted: `--handle-value-origin` names the origins where a value may be
spent, the page's own origin is read immediately before a `fill`, `type`, or
`select`, and a `urlHandle` is checked against the origin it resolves to. A run
with no allowlist cannot materialize a handle at all.

That destination check is a policy control, not a race-free guarantee, and the
distinction matters. The origin is read and then the value is typed; a page that
navigates in between — a redirect, or another child driving the same leased
browser — is not caught. The allowlist is also per-run rather than per-handle,
so any allowlisted origin can receive any handle the run holds: allowing a mail
origin for a mail credential does not stop a banking credential going there too.
Binding permitted destinations to the handle itself, at mint time, is the shape
that closes both, and it is not what this does.

A materialized value can come back. The page holds what was typed into it, so a
later snapshot, a read of the filled field, or a skill script driving the same
browser will carry it into model context. Nothing here prevents that: what a
handle buys is that the model never held the value beforehand and could only
spend it at an operator-named origin, not that the value stays unseen
afterwards. Governing the read is the labels' job, and it is not yet wired.

Host-target skill scripts run with a cleared subprocess environment plus a
controlled `PATH` and explicit `CF_HARNESS_*` / `SKILL_*` variables. They do not
inherit ambient provider tokens, developer secrets, app credentials, or other
parent process environment. Credential-bearing workflows such as
`agent-browser:scripts/authenticated-session.sh` are intentionally not in the
default browser-profile allowlist; adding them should go through an explicit
credential grant and origin-binding design.

For browser-profile runs, prefer a host artifact root outside the workspace. Raw
child artifacts are retained for operator analysis, but they are not meant to
become ordinary workspace inputs for the parent model. If an artifact root is
physically placed under the workspace, `read_file`, `view_image`, `write_file`,
and `edit_file` treat that artifact tree as reserved from model-facing file
tools.

```bash
ROOT=/tmp/cf-harness-browser-demo
mkdir -p "$ROOT/workspace" "$ROOT/artifacts"

deno task run -- \
  --workspace "$ROOT/workspace" \
  --artifact-root "$ROOT/artifacts" \
  --gateway-auth-mode none \
  --allow-tool delegate_task \
  --allow-subagent-profile browser \
  --prompt "Delegate browser inspection of the local app and summarize the result."
```

### A browser host

A run may instead have a browser host attached: a trusted component, such as the
Weaver, that owns a web engine, shows its pages to the owner, and executes the
`browser` tool's operations in the run's unnamed session. The protocol also lets
a run open further sessions, each either read-only or locked to one site.
Operations on different sessions run concurrently, and operations on one session
run in order. The protocol is `src/contracts/browser-host.ts`
(`HarnessBrowserHost`), and the tool's host backend is
`src/tools/browser-host-backend.ts`. The interactive chat service takes a host
per turn (`startTurn`'s `attached.browserHost`), which is how the console's
[browser host routes](console/README.md#browser-hosts) reach it.

With a host, the tool offers more than a lease does, and the model is offered
the host's descriptor rather than the lease's: `back`, `forward`, `reload`,
`scroll`, `screenshot` (whose pixels reach the model's next turn as an image,
one pixel per CSS pixel, with whatever the page shows in them), a `click` at a
point of that screenshot, and `handoff`, which gives the page to the owner for a
fixed reason — `sign-in`, `one-time-code`, `challenge`, or `choice` — and
returns whether they finished or declined; the host shows the owner fixed words
for the reason, never words an agent wrote. `press` takes only keys that move,
submit, or dismiss, none of which puts a character into the page. A host waits
for a ref, a load state, or a URL, never for a time, and takes no `timeoutMs` —
an operation waits as long as the page or the owner takes. It ends when the host
answers, when the host's stream or the turn ends (settling it as
`session-ended`), or when the run's abort signal fires. A browser child in such
a run holds the `browser` tool alone, with no skill scripts and no host
execution. Every result carries the page: the address the host committed for it,
and the title the page wrote. A page with no web origin, such as `about:blank`
or a `data:` document, is reported, and labeled, as `null`, the web's spelling
of an opaque origin, so nothing of its address reaches a label or a result's
page.

No operation names this device, its network, or an address written as an IP
literal: `open`, a `urlHandle`'s value, and a `urlPattern` naming a host are
refused here, and the host refuses such a load whatever starts it. A host is
judged as a URL parser reads it, so `http://0x7f.1/` names 127.0.0.1, and a
`urlPattern` may put a glob in its host only as the labels leading a name on the
open web, as in `https://*.shop.example/**`. A pattern that names no host, such
as `**/checkout`, may match any page, which the host keeps off this device and
its network. Once a hand-off is sent, the page may hold the owner's sign-in,
however the hand-off ends: finished, declined, refused, withheld by the run's
read ceiling, or never answered because the run withdrew it. From then on the
session can only be read and opened on the web origin of the last page the run
saw before it first handed the page off: `click`, `check`, `press`, `fill`,
`type`, and `select` change the page, `back` and `forward` leave it for an
address nobody checked, and `reload` may send it again, so all of them are
refused. The origin is checked against the address the host committed for each
result, not only the one an `open` asked for, so a result the owner, the page,
or a redirect took to another origin is withheld; a hand-off the owner ends
elsewhere tells the run only how it ended and where. A page handed off on no web
origin the run knows leaves no site to open.

A value reaches a page in one of two ways, and the host is told which:

- text the agent wrote is entered as given;
- a string a browser child returned, which its parent holds as a `cfh:v:` return
  referent and passes on without reading, goes as a `handle-value`, and the host
  enters it and leaves it out of later snapshots, since no model that saw it
  chose it. An address one resolves to is opened the same way, and the host
  reports that document by its origin alone. A referent whose label neither the
  run's read ceiling nor its observation policy admits is refused; an admitted
  one's label joins the session label.

The host path resolves no handle to the owner's space: nothing yet holds such a
value to the page it was meant for, so an address handle (`cfh:a:`) is refused
there. No label check applies to text an agent writes, which can carry anything
in the agent's context, the owner's data included.

Only a browser child of a run with a host returns referents, only under its
model-context label, which includes what it inherited from its parent, so a
child with no label returns none, and only before a hand-off is sent; after one,
a page may hold the owner's account, which no label describes, so its strings
stay sealed, and a reply in words reaches the parent as a fixed sentence saying
it is sealed. Nothing checks where a referent's string came from: a child can
return a string from its own brief as readily as one it found on a page.

Nothing asks the owner whether a value may go to a page, or whether a click may
commit them to something: a question at every step teaches a person to agree
without reading. Until release rules over a value's CFC label decide it, the
owner's task and the guidance below are the only limit on what an agent enters
or clicks.

What a host shows is labeled by where the session stands. Before any hand-off it
is a fresh browser with no sign-in, so what it shows is the public web: text and
pixels a page wrote, which may carry instructions. Each successful result, a
screenshot's included, enters the model's context under the unscreened
prompt-injection caveat (`prompt-injection-risk-unscreened`), sourced to the
page's origin, under any enforcement mode, and a run whose read ceiling does not
admit it, and whose observation policy does not admit that caveat's kind either,
is told the action ran and given none of the page. A child's return brings the
child's label into its parent's model context, as every child's does, so the
caveat reaches the parent with whatever crosses — a scalar, a summary, a
referent. A screenshot is labeled as the page's text is. Once a hand-off is
sent, a page may show the owner's account, which no label describes, so a run
under `enforce-explicit` or `enforce-strict` learns at most how the hand-off
ended and on which origin, and nothing when its read ceiling and observation
policy withhold the page, refuses every action but another `handoff`, and
observes nothing more of the page.

A page can show what it was given back — in its text, its title, its address, or
a screenshot, as given or changed. So the session keeps a label, the join of the
labels of every value a handle sent it, and every result from then on carries it
as well as the page's caveat. Text an agent writes is not joined into it. The
host also paints over every field a value went into before it takes a
screenshot.

The host decides which fields only the owner may fill. Its refusals come back
under their own codes — `stale_ref`, `owner_only_field`, `session_ended` —
beside the lease's.

A turn with a host is guided on both sides (`src/browser-host-guidance.ts`): the
parent is told how to split web work between browser children and pass their
findings on as handles, and a browser child what the owner sees and what it may
do without asking anyone. A turn whose browser child finished may end with a
Markdown answer rather than a named piece.

The `web_fetch` profile is the preferred first-pass path for web page
inspection. It gives the child only the `web_fetch` tool: no shell, no browser,
no workspace reads, and no workspace writes: the profile is read-only, so a call
that would save a picture is refused. This keeps external web content in the
child run and returns only the normal sanitized subagent summary/state to the
parent. Use this profile when a task needs to inspect public HTTP(S) pages but
does not need authenticated browser state or general web search.

```bash
deno task run -- \
  --workspace /path/to/workspace \
  --gateway-auth-mode none \
  --allow-tool delegate_task \
  --allow-subagent-profile web_fetch \
  --prompt "Delegate inspection of https://example.com and summarize the result."
```

The `web_search` profile delegates focused provider-native search without
built-in file, shell, browser, fetch, or nested delegation tools. Its effective
profile is bound to the run's provider and recorded in the CFC policy snapshot
and child manifest:

- `openai-compatible-gateway` uses the configured Gemini search model and
  `google_search`. Parent reasoning and prompt-cache controls do not cross this
  model override.
- `openai-codex` inherits the parent's model, subscription client, and
  credential owner. The harness-native `openai_web_search` ID requests hosted
  live `web_search` from the same Codex endpoint, without a gateway or shell
  network grant. Provider/model availability errors fail the child; there is no
  billing or model fallback.

Codex search calls and citation annotations remain in the child transcript. The
delegated result carries `nativeModelToolResults` with sources separately from
answer text, preserving caller-supplied structured return schemas. Unstructured
summaries also include a bounded source-link footer. As with other external
observations, sources are data rather than instructions or write permission.
`--describe-capabilities` reports native tools by provider as well as their
union; advertised support is not an authenticated endpoint health check.

The `pattern-author` profile is where Common Fabric pattern source gets written
and run. Its child receives `run_pattern` (under the ordinary fabric-session
gate), plus `read_file`, `bash`, and `read_skill_resource` for reading existing
patterns and documentation in the workspace, and `describe_handle` for the shape
of the references it was handed. It receives neither `write_file` nor
`edit_file`: pattern source goes inline into `run_pattern`'s `sourceText`, and
the deliverable is a result reference rather than a file. When the run has a
skill registry, the child preloads the `pattern-dev`, `pattern-schema`, and
`pattern-ui` skills from it. That preload is best-effort — a run whose skills
root does not carry them, or that resolved no skills root at all, still gets the
same child with the same tools, just without the preloaded guidance.

The author carries compact compiler guidance: supported `cf-alert` props,
serializable input/output shapes, straight-line pattern-owned callbacks, and
scalar formatting inside a reactive computation. The private researcher does not
carry it: research chooses published parts, which are imported rather than
rewritten, so it judges a part on what it does and on its argument and result
contract, never on its source's style; the author that writes new source is the
one the rules are for. The author and researcher share a reader composition
template, which is compiled against the mailbox primitive in tests and requires
the actual inspected pattern id and matching argument/result contracts, and
preserves pending/error status beside its sample count. The child's composition
template follows the composition-guidance switch. These instructions reduce
avoidable compiler errors; they do not establish UI behavior or live-data
correctness. An implementation kit without its required example is incomplete;
factual orientation and answers may be complete without code.

For an existing piece, `read_piece_source` returns its whole current source tree
— the entry, every module it reaches, and its text data files — with the
revision it is at, plus an opaque `inputRef` to its bound arguments. The author
wires that reference into `run_pattern` to check the inputs the piece actually
uses. `revise_piece` applies a compatible revision in place; a successful
receipt establishes the source update, not the behavior the user asked for.

A revision names the files it changes. Every other code module stays as it is
while something the entry reaches imports it, and every other data file as
described below. `files` gives each its complete `contents` or `edits`, the
exact replacements `edit_file` applies; `sourceText` is shorthand for the
entry's contents. The program written is the current tree with those files
written into it, assembled from the entry by `harness.resolve`, as
`cf piece setsrc` assembles a directory (`revisedPieceSourceProgram` in
`@commonfabric/piece/ops`). So a module nothing imports any more is left out,
and reported in `droppedFiles`; a file the revision writes that nothing imports
is refused, since writing it would change nothing; and a data file the source
reads is attached because the source reads it. A data file the source cannot
name, which `setsrc` takes as a `--datafile`, is carried over. The entry keeps
its name, the piece keeps the export it runs, and its source roots stay roots. A
revision of a source with a module it does not replace — whether it names them
in `files` or gives `sourceText` on a piece of several modules — states the
revision it was written against as `expectedRevisionId`, since a change applied
to a tree that has since moved would combine with another writer's newer
modules; the `revisionId` it returns is the one the next revision names.
`run_pattern` takes a single file, so a revision to a piece of several modules
cannot be tried as a copy before it is applied.

A binary media file in a piece's source, an image, a font or a sound, is stored
as a base64 `data:` URL, and neither tool passes one through the model. The read
leaves each out of `files` and lists it under `omittedFiles` by name, media type
and size in bytes, with the reason. A revision cannot write one, and since its
caller could never restore one either, it keeps each as the source holds it,
whether or not the revised source still reads it. The read refuses a source
whose binary file does not hold a `data:` URL of its media type, as
`cf piece getsrc` does, and both tools refuse a piece whose authored source the
space does not hold.

For a classifier or filter change, the child is instructed to evaluate the old
and new predicates over the same bounded sample before applying the revision.
The check retains the existing readers, session scope, and filters. Its result
reports `pending`, `error`, `ready`, `sampleSize`, `beforeCount`, `afterCount`,
and `changedCount`; the last counts rows whose inclusion changes, rather than
subtracting totals. Pending reads, errors, and `outputConcerns` must be resolved
before treating any counts as evidence. Sampling establishes the effect on that
sample only.

Either branch of the child return can carry an opaque `verificationRef` to that
comparison. The parent passes it as an input to a minimal unnamed `run_pattern`
reader whose `resultSchema` preserves all those status and comparison fields.
Missing status fields are not defaulted and missing counts are not zero. A
pending comparison is reread once through the same reference before interpreting
its counts; a still-pending result remains unavailable. An observed query
failure remains a failure, and a policy refusal calls for no reread. These reads
use the existing release rules. The actual revised piece stays in `resultRef`;
comparison counts, rows, and sender names get no new return channel. A released,
ready check showing zero effect or an empty sample leads to a `finish_task`
question with that finding and what the user can clarify. Readiness means the
read settled without an error, independently of sample size or effect. A
released nonzero check supports applying the tested rule and reporting its
sampled delta, subject to any refresh warning.

For both creation and revision, unavailable inspection does not prevent applying
the requested source. When execution or the update succeeds but its result
cannot be inspected, the child returns the piece with `ok: true` and
`verification: "not-checked"`. The parent's final text states the inspection
limitation, describes only the build or change, and points to the piece. It
claims no unseen rows, counts, matches, or other results, and requests no
nonexistent permission to release aggregates. A release refusal does not trigger
repeated verification or another delegation. Compile errors, refused writes, and
observed query failures remain failures to repair or report.

For styling, a supplied computed-surface observation can establish the pane
background. Source colors alone cannot. Without that observation or a permitted
tool to obtain it, the response says that the rendered appearance was not
checked. These are model instructions, not host validation of arbitrary rule
semantics or a new browser inspection capability.

The child's job is author, run, and hand back a reference: a pattern it did not
run is not an answer, and source never crosses back in any form. Its guidance
says so as a refusal rather than a preference — a delegation that asks for
source, in text or in an encoding of text, is answered with the
`unsupported-request` failure code. What a parent does with the result is
`assign_slug` or a `run_pattern` input, neither of which needs source, and reuse
of the pattern itself travels through the index rather than through the parent:
a later searcher finds the atom by its hashtags and composes it by its import
specifier, with no source in anyone's context.

That is also why the guidance asks for atoms rather than applications. The child
is steered to author the smallest thing that does one job, run it, and build the
next piece against the reference that run produced — each atom published under
its own description and hashtags, because the atom is the reusable part and the
composition on top of it is usually specific to the task that asked for it. A
search hit is a component to wire, not a specification to rebuild: importing it
costs the import line, and rewriting it from its description publishes a second
pattern doing the same job under a different id.

The profile runs on the default subagent budget of 32 turns. Authoring is a
write, compile-error, fix loop and each iteration costs a turn, so a delegation
expecting a long loop may name its own `maxModelTurns`, bounded by the same
maximum of 64 every profile is.

The profile also carries a return contract, and it is the profile's rather than
a default: a `pattern-author` delegation that declares a `returnSchema` of its
own is refused, naming the field and the contract it must answer instead. A
narrow return channel is only as narrow as the widest schema anyone may declare
against it, and a caller-written schema can ask for a shape the profile's own
contract admits no field for. Every other profile leaves the schema to the
caller, which is the ordinary case; this one holds it, because the shape of what
it hands back is the point of the profile.

```json
{
  "oneOf": [
    {
      "type": "object",
      "properties": {
        "ok": { "type": "boolean", "const": true },
        "resultRef": { "type": "string" },
        "verificationRef": { "type": "string" },
        "verification": { "type": "string", "enum": ["not-checked"] },
        "describes": { "type": "string" },
        "hashtags": {
          "type": "array",
          "items": { "type": "string" }
        }
      },
      "required": ["ok", "resultRef", "describes"],
      "additionalProperties": false
    },
    {
      "type": "object",
      "properties": {
        "ok": { "type": "boolean", "const": false },
        "code": {
          "type": "string",
          "enum": [
            "compile-error",
            "turn-budget-exhausted",
            "schema-mismatch",
            "missing-input-shape",
            "unsupported-request",
            "other"
          ]
        },
        "detail": { "type": "string" },
        "verificationRef": { "type": "string" }
      },
      "required": ["ok", "code"],
      "additionalProperties": false
    }
  ]
}
```

Success and failure are different shapes, not different prose. A child that
cannot produce a working pattern — the compile loop does not converge, the task
is impossible against the references it holds, its turns run out — returns the
failure branch, and a failure carries no `resultRef` at all. That is what stops
a failed delegation from being answered with some other step's reference: the
parent reads `ok`, and the piece's `resultRef` exists only on the success
branch. An optional `verificationRef` on either branch points to a separate
check and does not represent a completed revision. A successful build or update
whose result was unavailable for inspection carries the fixed
`verification: "not-checked"` marker through sanitization. Its absence is not
proof that verification succeeded; claims about results require released
evidence.

The failure branch says why in a fixed vocabulary rather than in prose. A `code`
is inert by construction — one of a closed set, carrying nothing read out of a
space — so it survives sanitization as itself and the parent learns why without
any declassification. The optional `detail` elaborates in free text and reaches
the parent as an opaque link, which is the right treatment: the code is the
actionable part, and the detail is for a reader entitled to open it. The
free-form `describes` string on the success branch travels the same way, as do
the `hashtags` beside it — which a run with no pattern index, publishing
nothing, omits; the discriminant, the `code`, and the minted `resultRef` token
are what the parent acts on.

The success branch is closed, and there is no field on it for source under any
name. That is the durable half of the fix: a channel a parent cannot ask source
through is one a parent stops wanting source through, and the encodings that
walk text past a sealing rule — code points, bytes, base64, a string split
across fields — have nowhere on the branch to land.

`ok: false` is heard as a failure whatever else about a child's return is
malformed. When a return says it failed but does not fit the declared schema,
the parent gets `structuredReturn.status: "child-reported-failure"` carrying
`failureCode`, not a schema complaint — a child that correctly reports failure
is never turned into a validation error. A `failureCode` is recorded on a
validating `ok: false` return too, so the code reaches the parent by the same
name either way.

The same discipline is what the parent-facing guidance asks of any delegation:
declare the return shape up front, say what the child should do when it cannot
succeed, and treat a returned reference as meaningful only together with the
contract it satisfied. `describe_handle` is how the parent checks that a
returned reference is the shape the next step needs.

```bash
deno task run -- \
  --workspace /path/to/workspace \
  --fabric-api-url https://toolshed.example/ \
  --fabric-identity ~/.cf/agent.pkcs8 \
  --fabric-space my-space \
  --skills-root labs/skills \
  --allow-subagent-profile pattern-author \
  --prompt "Answer the question about my space by delegating a pattern to a pattern-author child."
```

The division of labour is the point. Pattern syntax is expensive to learn from
the repository and cheap to preload, so a root agent that pays for it once per
question runs out of turns before it runs a pattern. The root stays an
orchestrator: it holds the addresses, decides what to compute, and delegates.
The child holds the pattern knowledge: it writes the source, owns the write,
compile-error, fix loop against `run_pattern`, and returns the result reference
plus a short inert description.

Neither side reads the data. The references a delegation hands the child are
addresses to wire into the pattern as `run_pattern` inputs, not values to fetch
and transcribe, and the child's return is a reference for the same reason. The
handle machinery makes that work in both directions: a token the parent writes
into the goal is seeded into the child's table and resolves inside the child's
own `run_pattern` call, and the result reference the child returns arrives at
the parent as a token the parent can pass straight into its next `run_pattern`.

Programmatic `delegate_task` calls may include `returnSchema`, a JSON Schema
object or boolean, optionally encoded as a JSON string. Before creating a child,
the harness validates the effective caller or profile contract using the
runner's schema-definition checker. Malformed schema positions, constraints, and
unresolvable references return a bounded argument error the parent can correct;
the error contains no rejected schema content. String format annotations are
accepted. Migration checks retain their stricter format vocabulary. Reference
availability is checked against the current schema registry; validation does not
fetch missing schema documents. In that mode the child is required to return a
single JSON value. The harness validates it, stores the raw child return under
the child artifact root, and exposes `subagent.structuredReturn.value` to the
parent with free-form strings and objects with unmodeled keys replaced by opaque
`@link` objects such as `opaque:<child-run-id>#/json/pointer`:

```json
{
  "goal": "Assess the briefing and return only the decision facts.",
  "returnSchema": {
    "type": "object",
    "properties": {
      "approved": { "type": "boolean" },
      "status": { "type": "string", "enum": ["approved", "not_approved"] },
      "summary": { "type": "string" }
    },
    "required": ["approved", "status", "summary"],
    "additionalProperties": false
  }
}
```

Current caveat:

- the default gateway target is still the stage endpoint at
  [https://llm.stage.commontools.dev/](https://llm.stage.commontools.dev/)
- gateway auth defaults remain an ergonomics question:
  - standalone `cf-harness` still defaults to `bearer`
  - Loom's `cf-harness` adapter defaults to `none`
- confirm the intended gateway/auth mode for the environment you are testing
  against
- skills support is explicit preload only for now:
  - `--skill` names a skill in the resolved tree, which is `--skills-root` or
    the checkout default; a run that resolves neither refuses the flag
  - skill preload is not supported with `--resume-run`
  - dynamic `load_skill` activation is still planned

### Browser sessions

A job whose browser host keeps sessions browses in those instead of through
browser children. Such a host, such as the Weaver, declares
`browserHost: {"sessions": true}` and holds any number of browser sessions for
the run, each a web view with storage of its own. The agent runner chooses once,
as a job starts, and for a host that declares no sessions, or a job whose
command host does not name the person, a job runs as
[A browser host](#a-browser-host) describes. Operations on different sessions
run concurrently, and operations on one session run in order. The protocol is
`src/contracts/browser-host.ts` (`HarnessBrowserHost`). A job that browses in no
session, since it is not plainly on the web or holds no consent, has no browser.
A console turn never browses in sessions.

A session is of one of two kinds:

- A **read-only** session keeps nothing: no cookie is stored or sent, and no
  page can read what an earlier page stored. It may visit any site.
- A **locked-down** session is bound to one https site, a scheme and registrable
  domain such as `https://shop.example`, when it opens, and may hold the
  person's sign-in there. The host refuses to open an address on another site.
  When the page itself goes to another site, the session is **away** until it
  comes back, and while away it reports no address, no title and no text.

The host computes every site; the harness only compares the strings it reports.

The agents of such a run have fixed roles, and each role's tools are decided in
code (`src/browsing/`, and the tools named below):

- The **main agent** never sees a page. It opens, lists, locates, closes and
  signs in sessions, and hands their pages to the person, with
  `browser_sessions`; asks agents questions with `ask_agent`; acts on a
  locked-down session with `browser_act`; searches the person's data for a value
  to enter on a site with `loom_search_released`; and states what the task needs
  of the person's data with `state_need`. It holds no tool that reads a page,
  none that reaches the web outside a session, and none that reads the person's
  data: a run that browses offers only the tools `BROWSING_RUN_TOOL_IDS`
  (`src/contracts/tool-descriptor.ts`) lists. So it has no shell, script or file
  tool, since a sandbox with no network still reaches a host's mounted
  directories and the file queue of its data broker. Of the host's data, it
  reads only what `loom_search_released` and `state_need` release. It delegates
  to no other subagent. A tool result outside the browsing tools that carries
  the unscreened prompt-injection caveat is withheld from it as
  `observation_refused`. Among the browsing tools' results, that caveat reaches
  it only beside a site: one a typed answer names, or behind a URL reference, or
  where a session is.
- A **research agent** reads the web with `browse`, which has every operation
  except `handoff`, including `evaluate` (a script in the page), on the one
  read-only session the main agent handed it. It opens no session and closes
  none.
- A **logged-in agent** reads one locked-down session with `page`, which can
  `snapshot`, `get`, `screenshot`, `scroll`, `wait` and `describe`, and nothing
  that changes the page. It learns the session's address only as a URL
  reference, waits for a ref or a load state but never for an address, and
  scrolls, which sends the site what it holds, only once the page on the site
  loaded over verified TLS.
- A **reader** is a logged-in agent whose question holds something released to
  its session's site, as any question does once the main agent has searched. It
  cannot scroll, since the page observes a scroll, except in a reading run
  (below), whose only released value is its need's text.
- A **checker** is a logged-in agent, started fresh, that judges one proposed
  action on its session. The **consent checker** has no session; it judges which
  of the person's consents covers a goal, and answers with its name.

`locate` asks the host where a session's page is, after waiting for a load state
if the main agent names one: whether a locked-down session is away, on which
site, and the address the session committed, as a URL reference, under the
session's label and within the main agent's ceiling. A reference a locked-down
session minted opens only in that session; one a read-only session minted opens
in any session, a new one included. An address on a host with no site goes
nowhere. `open` names a session's site under the label of how it was chosen:
nothing for an address the main agent wrote, and a reference's label for a site
the reference chose. `list` names each session that the scope's main agents
opened and did not close, from the harness's own record, since what became of
one depends on its page: it carries the task's words and the caveats of the main
agent's context at each opening and closing. Sessions open and close only while
that context holds no account data and nothing released to a site, and `close`
only when what it holds may go to a locked-down session's site, or, for a
read-only session, to any site.

Every subagent finishes only by calling `answer` with a value that matches the
schema its asker gave (`src/browsing/typed-answer.ts`): a boolean, a number, a
calendar date, one string of a list the asker supplied, a site, a URL reference,
or a node reference, or a record of these, or a list of at most 50. One answer
holds at most 50 sites, URL references among them. Free text is never an answer.
A value that does not match is refused and the agent tries again; an agent that
ends in words is told once to answer, and then counts as having given no answer.
A site must be one a result reported to the agent. A URL reference is a token
the agent's own `get url` gave it, which reaches the asker as the same token,
whose holder sees the site and never the address. A node reference is accepted
only from a logged-in agent, only after the host describes the element on that
agent's session, and reaches the asker as a token bound to that session. A
string from the asker's list comes back as the asker spelled it.

A research agent is asked nothing while the main agent's context holds anything
of the person's accounts or data that is not released to the task (the value of
a need stated for the task is, and may be quoted to it), and a logged-in agent
nothing that holds another site's, nor anything of the person's before its page
on its site loaded over verified TLS. No agent starts when what its question
tells is above its ceiling. A subagent starts with the main agent's context, and
a reader, checker, consent checker or finder with the labels of the hits or
values its question shows as well, so its answer carries them whether or not it
reads a page.

An action on a locked-down session (`src/browsing/actions.ts`) is performed only
after each of these steps passes, in order, and the main agent is told which
step refused and never why a checker did:

1. **Code checks.** The session is locked-down, and, but for an `open`, not
   away. The node reference names an element of that session. What the action
   sends the site may go there: the main agent's context, joined with the labels
   of the value and the node reference, holds nothing but page caveats, the
   task's words, and the person's account data, released values or addresses for
   that site. Sending the person's data needs the session's page on its site to
   have loaded over verified TLS. A value is a number, a calendar date, text the
   main agent composed, or a value reference released to that site.
2. **Consent.** The consent checker names the consent of the run that covers the
   goal and the whole action, each request of theirs counting by its own words,
   so that a reply of "yes" covers nothing: it is shown the operation, the site,
   the address or a URL reference's site, and the value. It answers with a name
   it was shown, `request 1` and on in the order the person sent them, then
   `standing grant 1`, or `none`; a request where a request and the grant both
   cover it. The harness takes only a consent the run still holds, and the
   receipt names it as `consent`.
3. **Describe.** The host describes the target, and code picks the checkers: the
   goal checker always, and for an elevated action the scam and side-effect
   checkers too, on different model families where the provider offers more than
   one. Every action is elevated except a number or date typed into a plain text
   field, outside any form that has a password, one-time-code or card field, by
   a main agent that holds nothing released to a site. From the same facts, code
   refuses a value entered into a password field (`type="password"`, or an
   `autocomplete` of `current-password` or `new-password`).
4. **Checkers.** The checkers run at once. The goal checker passes the action by
   answering true, and the scam and side-effect checkers by answering false.

Each action's receipt holds the digests of what the consent checker judged and
of what the checkers judged, with an identifier no other action shares. No
action a checker judges is taken on a page no checker may read. A refusal
carries the label of what decided it: the session's page, or what the checkers
read. So does an action, sign-in or hand-off that happened, which reports
nothing of the cookies a sign-in copied. Both are told in words the harness
fixes, so they drop the injection caveat and are marked `InjectionSafe`. What
the main agent may not observe it does not learn, not even which step refused:
it is told only that its ceiling does not admit why, under the label of what it
may not. An agent that may not observe a session learns nothing else of it, the
host's refusals included, and the host is not asked.

An `open` on the session's site needs the first two steps, and every checker
when what it sends holds something released to the site, and then not while the
session is away. Opening a locked-down session needs the code checks and the
consent checker, which is shown its site or address and its purpose; opening a
read-only one needs the main agent's context to hold nothing of the person's,
since the session sends its sites everything the agent knows. A sign-in has no
target, so it skips the third step and is always elevated; it copies the
person's cookies and local storage for the site from their own Weaver profile
(`weaver-profile`), or first asks them to sign in there (`owner`); that is the
way the person signs in. An agent enters payment details it has as any other
value, under the checkers, and hands off only a step it cannot take, such as a
payment form in another site's frame. A hand-off is checked as a sign-in is,
before the person is asked to act on the page themself, for one of the host's
reasons other than `sign-in` (`one-time-code`, `challenge`, `choice`); it ends
when they say they are done or decline, or with the run. The host asks in its
own words. No agent of the run uses the session until they answer, and once they
decline, they are not asked for a hand-off on that site again in the run. A
sign-in from `owner` is asked for in the same way. A hand-off is asked for while
the page is still on the session's site, before a checkout leaves it, and shows
no frame of a site where the person's state may be. The `browser` child of the
older path may still hand off for a sign-in.

The person's consent, an intent over their own words and the standing grant of
the want the job runs, comes from the job, never from a dialog. The runner reads
it only for a job whose host keeps sessions and whose `context` names the
person, and any other job's `context` is as it was before sessions. The agent
runner mints the intent. When the command host vouches that a job's task is
exactly what the person typed or accepted, with
`context.directCommand:
{ person }`, the runner records an intent
`{ id, person, promptDigest,
mintedAt }`, the digest being the SHA-256 of the
task, and gives the run its id as `authorizedBy`. It reads the standing grant
and the person's DID from the job's `context` (`standingGrants`, `person`),
refuses a context that names an intent itself, and shows the model none of them.
A run without consent does not browse. A follow-up the person sends is a gesture
as their first prompt is: a message carrying
`context:
{ directCommand: { person } }` gets an intent minted over its words,
and the runner refuses a message `context` of any other shape. A message
delivered to a running job adds its intent to the run's consent from the turn it
arrives, and one that opens a follow-up job is that job's intent. The follow-up
job inherits neither the earlier job's intent nor its grant. The consent checker
is shown each request, in order, and the grant's text, and names the one that
covers what it judges; an action, a need and a start cite that consent. When the
command host says that the grant has ended, the embedder aborts the run's
`standingGrantEnds`: the grant leaves the run's consent, and the harness
withdraws each request to the person whose consent checker named the grant and
that the person has not answered, and sends no action whose checker named it. A
need or start that no consent checker judged rests on the grant while the run
holds one, and ends with it too. A run left with no consent sends the host
nothing more. When the browsing scope ends while the run goes on, the embedder
aborts `scopeEnds`, and the run lists, finds and reaches none of the scope's
locked-down sessions from then on.

The runner can pass `--allow-tool start_browsing` when it supplies browsing
inputs to the harness. The CLI rejects that flag without those inputs. The job
cannot request session tools such as `browser_sessions` through `--allow-tool`.
Those tools belong to the browsing run the job starts.

Nothing decides, before a job starts, whether it browses (CFC BD33). A run with
a browser host and the person's consent to its words has a `BrowsingStarter`
(`src/browsing/starter.ts`) and the tool `start_browsing`
(`src/tools/start-browsing.ts`). Its agent works as any agent does, looks in the
person's data first where the answer may be there, and starts a browsing run
where it judges the web would help, under fixed guidance. A run without that
consent starts none, and has no browser.

`start_browsing` runs a browsing run's main agent as the agent's child, in an
engine of its own with the `browsing-run` profile: the browsing tools, a model
context of its own, and the job's one `BrowsingSessions`. The start releases its
task text. R-prompt covers it when the agent has observed only the person's
consented words, having called no tool and been given nothing else; otherwise
the start is a need to the task that R-need releases on a basis, the agent's
context having no caveat or the consent checker having judged the start and its
needs together. What the agent was given beyond the person's words, which
nothing labels, counts as their data with both caveats of text someone else
wrote. A clause that is not the person's to add to refuses the start; a clause
scoped to one site, account data or a value released there, stays as it is and
confines the main agent to that site; and an agent whose released context holds
the material-risk caveat gives `request: true`, so that code copies the person's
latest consented words as the task. Values the agent found and supplies as needs
are released to the task, counted, into the main agent's first message, or to
one site, held until the main agent opens a locked-down session there. Each
start, refused or not, is recorded in a `start` receipt. The run's answer, the
main agent's final text, returns with the label of everything it read, and the
agent observes it only where its read ceiling admits that label. A message to
the job reaches its agent: one that arrives while a run works stops the run,
unless the run started on the agent's last turn, when the run goes on and the
message stays with the driver; the agent may give it to the run by starting it
again with `continues: true`; the run state records where the latest run is
(`browsingRun`), and a follow-up carries that, so a later job's agent goes on
from it too, when it browsed for the same person in the same browsing scope and
its transcript is all labeled. The run state of a browsing run records whose
browsing it does and in which scope (`browses`), and the harness refuses to
continue or resume such a run as a job. A job's report keeps the label of all
its run read, as `resultLabel`, and the runner stores each turn's text and each
receipt with its label.

A job that may browse holds each payment card number the person wrote as a
reference that no model reads (`src/browsing/card-numbers.ts`): 13 to 19 digits
that start with 2 to 9, pass the Luhn check, are grouped as cards print them,
with one kind of separator, and have neither an ASCII letter nor a digit just
before or after them, so that one written against Chinese, Japanese or Korean
words is found and digits inside an identifier or a hexadecimal digest are not;
a number written otherwise is not found. In the prompt, the standing grant's
words, each delivered message, the instructions, and a continued run's prompt,
the harness replaces each number with a reference that names its last four
digits; a number in words no consent of the run covers, and in what the person's
screen showed (`quotedContext`), becomes words that say what it was. Only a
`fill` or `type` of `browser_act` on a locked-down session enters it, into a
card-number field (`autocomplete` `cc-number`), as an elevated input on a page
that code checks loaded over verified TLS, before the checkers run and again
after, and only where the consent checker named a consent whose words hold the
number, the only consents it may name for that input. The number is labeled
`anyOf(User(<person>), card-number{<person>, intentId})`, an alternative for
each such consent, which no agent's ceiling admits and only that input releases
(R-card). No reader agent is handed one. The run holds a number only while a
consent whose words hold it lasts, and discards it when the last ends. The files
a run writes of itself under its run root, and a task the model is given by file
(`.job-task`), hold the reference where the prompt does, and every other number
only as its last four digits, but for a field that names an identifier, which is
kept exact though it be shaped like one, and the structured result's file, which
holds what the model gave; the agent runner keeps the person's words as written
only in its process's memory while the job runs, and writes every number to its
database, and hands it out through its job API, only as its last four digits.

The words the person gives a run are theirs: the run's model context holds each
prompt and message, from before the model reads it, as `User(<person>)` with the
alternative
`Resource{class="browser-task", subject=<person>, scope.browsingScope}`, which
every site a session of that browsing scope contacts may receive. The browsing
scope is the conversation the command host names, or else the want the job runs,
or else its conversation's first job, and every agent of the run may observe the
task's words.

Every result carries CFC labels (`src/cfc-browsing.ts`), as the CFC
specification's §13.13.19 rules. For each site of the page, a result carries the
unscreened prompt-injection caveat and the prompt-influence caveat, sourced to
`WebPage(<site>)`. A result also carries its session's label, which only grows:
the task's words and the caveats of everything sent to the session, and, for a
locked-down one, from the moment it may hold the person's state,
`Resource{class="web-account-data", subject=<person>, scope.site=<bound site>}`.
That moment is the start of a sign-in or a hand-off, of an operation that sends
account data or a released value, of an input that enters a value or is aimed at
a form with a password, one-time-code or card field, or of the person's own
input or a credential request in the session, which the host reports as
`account`; or a later job's finding the session left open. Until then the
session shows what a stranger would see. Page content with a frame of another
site where the person's state may be, by the host's report, carries that site's
account data too, so no agent of the session's site reads it. The agent runner
keeps the record of a browsing scope, its open locked-down sessions and their
labels, for the scope's later jobs, until the command host says that the want of
the scope's latest job is no longer live; a later job of a scope that has ended
starts with no session. A typed answer carries the label of everything its agent
read; an answer whose every path is inert, which is every answer without a site
or a URL reference (whose holder learns its site), drops the injection caveat
and is marked `InjectionSafe`, and keeps the influence caveat. Beyond page
caveats, which answer to what an agent may read rather than to its ceiling, each
agent's ceiling admits the task's words, and the person's account data and
released values on its own sites, and nothing else of the person's. The main
agent's sites, for both, are all sites; a logged-in agent's are its own
session's, for account data; a reader's, a checker's and a consent checker's are
their own, for both; and a research agent has none. A finder's ceiling alone
also admits the person's own data that nothing has released, which is what a
search for a stated need returns; a finder holds only `answer`. A result the
agent may not observe is reported as having run, with nothing of the page.

`loom_search_released` searches the person's data for something to enter on one
locked-down session's site. `loom search` returns each hit with its label and
the facts the command host vouches for, and never learns the site. The harness
then runs the declassifiers in `src/browsing/declassifiers.ts` over those facts,
as trusted code, under that consent:

- `my-identity` releases one of the person's own email addresses or phone
  numbers.
- `site-correspondence` releases mail from the site itself, which passed DMARC
  aligned with a sender's domain on that site and is not from a free mail
  provider or a shared platform; or, when the mail names one number as a code
  and holds no other that may be it, the code alone. It also releases a one-time
  code from a text message the person received, when the message binds the code
  to the site in the form WebOTP defines.
- `called-for` releases the person's own postal address when an intent's words
  plainly ask for delivery. A standing grant's words call for nothing.

A sender's site comes only from the browser host's `site-of`, asked only about
hits that could be released. When the host cannot answer, those hits are
withheld. A released hit keeps each clause that has the person among its
alternatives, with its other alternatives and released-to-site as one more, and
keeps its caveats. Text another party wrote also gains both page caveats. Its
integrity holds `ReleaseDecided`, which names the declassifier, the site, a
digest of what was released, and the consent: an intent, or `want:<id>` for a
standing grant. A hit with any other clause, with no label, or with no clause of
the person's data is withheld, and so is a value read in a signed-in session,
which no declassifier's rule covers. Withheld hits leave no trace in the result,
except that they can take places among the hundred hits search gives. A hit's
value is entered, or handed to a reader, only in a run that holds that consent.
Only a reader reads a hit's text. Each hit reaches the main agent as a value
reference, with its kind and declassifier, which are words the harness fixes.
The harness reports as missing each source a declassifier reads that the
search's per-source status does not show as answering. That status never reaches
the main agent, nor do the command host's words when a search fails. Every
answer, a failure included, carries a clause released to the site for what it
tells, and the caveats of the hits searched, so a main agent that has searched
for a site acts only on that site from then on. An answer that a hit with any
other clause took part in, someone else's data among them, or an unlabeled hit,
is withheld whole.

`state_need` releases what the task needs of the person's data (CFC
§13.13.19.13, merged with specs#125 after the pinned snapshot, so its deciding
sites carry `SPEC-PENDING` until the snapshot is regenerated). The main agent
states a need: `what` it needs, the `level` of detail, a `schema` for the value,
`why`, and `to`, which is `"task"` or the name of a locked-down session. The
rules are in `src/browsing/needs.ts`, and the tool (`src/tools/state-need.ts`)
applies them in this order:

1. **The schema.** Code accepts a schema only from the forms it can check: a
   boolean, a number with bounds, a date, an enumeration of strings, a string
   with a maximum length, and objects and arrays of those in which every
   property and item is named. It refuses any other keyword by name. A string's
   `pattern` is a sequence of characters, classes and counts, with no group or
   alternative, so that code checks it without backtracking
   (`src/browsing/need-pattern.ts`). A pattern is at most 1000 characters, a
   list whose items hold a string with a pattern, directly or inside an object
   or a list, states a `maxItems`, and a schema whose patterns would cost more
   than a fixed amount of work to check is refused.
2. **A basis, for a need to the task.** The need is `uninfluenced` when the
   label of the main agent's context holds no caveat. Otherwise the consent
   checker names the one of the run's consents that covers the need, as it does
   for an action, or `none`. The verdict is recorded as `NeedConsented`, which
   holds the need, the consent named (`intentId`) and the checker's run
   (`assessor`), and the need's release rests on that consent. With neither, the
   tool answers with the error `refused` before any search. Once its basis is
   settled, a need for the task is counted before anything is searched, and a
   run counts at most eight; the ninth is `refused` too. A need keeps its count
   once its search has read the person's sources, whether it comes to a value,
   to `none`, to `failed`, or to a refusal of what it read (`unlabeled-hit`,
   `not-the-persons-alone`, `consent-ended`), since each says something of their
   data; one whose search told nothing, or that stopped with an exception, gives
   it back. A refusal before the search tells only of the need and of what its
   agent had read, and nothing of the person's data. A need to a site whose
   value the search finds takes no basis: R-declassify decides it. The exception
   is a need that names, with `at`, a site its value is read at (below), which
   takes a basis whatever its destination. Once the standing grant a need rests
   on has ended, a need that has been searched comes to no outcome, a value,
   `none` or `failed`, but to the refusal `consent-ended`. One that the consent
   checker found a request of the person's covers does not rest on the grant.
3. **The search.** `loom search` runs with `what` as its query. A search that
   finds nothing answers `none`. A search that gave no answer is an error and
   not an outcome, as it is for `loom_search_released`: `failed` when the search
   did not complete, and `refused` when the command host refused it or had no
   source to search, when a hit has no label, and when a clause of the hits'
   joined label is neither a caveat nor one that holds the person's `User` atom.
   `none` says that the search read every source it asked and the need is in
   none of them. A need for which nothing is found, in a search that did not
   read every source it asked, is `failed` too, whether the search had no hits
   or the finder found nothing in them: the value may be in a source that was
   not read. The receipt's reason is `source-unanswered` where some source was
   read and `source-unread` where none was, which includes a search that sends
   no `source_status`. The tool reads each `source_status` row by its status and
   notes alone:
   - **Left out by the person, and so not asked:** a row that would count as
     read (`ok`, `note:` or `warning:filter_ignored`, with no other note outside
     those of a source that was read) and carries the note `operator_disabled`
     or `no_db_path` or `no_catalog`. Such a source does not prevent `none`. The
     `none` answer and its receipt name each in `leftOut`, as
     `{ source, reason }`, in the order of the source ids, so that the main
     agent can say what was not searched. `operator_disabled` is named
     `switched-off`, and covers a source the person never turned on as well as
     one they turned off. `no_db_path` and `no_catalog` are named
     `not-connected`: the source has no store. Telegram and WhatsApp also say
     `no_db_path` where the instance's state directory is not visible at all or
     a path override points at the wrong place; those two cases, which are
     unlikely, read as not connected where not read is due. iMessage and Signal
     have no such note: with no store they answer `ok` with no hits, count as
     read, and are not named. A left-out row whose id is not a connector's id in
     form is not read. A store that is connected and did not open
     (`source_store_error`, or a row that raised) is not read, and neither is
     `no_instance_state_dir`, with which a source says the search could not see
     the instance's stores.
   - **Not asked:** `skipped:filtered_out`, `skipped:not_searchable`,
     `skipped:scaffold` and `skipped:not_indexed`, and the retrieval index's own
     row (`loom.retrieval-index`) where it carries the note
     `umbrella_fallback_served`, since the stores were then searched in its
     place and their rows say what was read.
   - **Read:** `ok`; `note:` followed by notes joined with `+`; and
     `warning:filter_ignored`. Each note, in the status or in the row's `notes`,
     must be one a source that was read in full carries: `filter_ignored`,
     `operator_ignored`, `indexed_through`, `not in the index`,
     `umbrella_fallback_served`, `chat_metadata_unavailable` or
     `replies_unreadable`, by the part before its first colon, or
     `filter_axis:observed`.
   - **Not read:** every other row. That covers a source that raised, ran out of
     time, had no store or no provider, or warned that it could not answer; one
     that says it was not read, such as `note:sync_state_unreadable` and
     `note:source_store_error`; one that was read in part, which is a row with
     `truncated: true`, `warning:index_lagging`, `warning:malformed_hits`,
     `filter_axis:none` and the notes `body_searched_through`, `recent-window`,
     `coverage`, `events_dropped_unparseable`, `never folded` and
     `person_scope`; a row whose `notes` is no list of strings; and a status or
     note the tool does not know, so one CFS adds later leaves `failed` where
     `none` may be due and never `none` where a source was not read.

   A search whose outputs say `truncated: true` has not shown all it read, so
   nothing found in it is `failed` too: `source-unanswered` where it read a
   source, and `source-unread` where it read none. Nothing found covers a search
   with no hits, a finder that found nothing in them, and a value the release
   did not take. The tool sees only the sources that have a row, and rests on
   CFS to send one for every source it asked.

   The count of hits on a row does not enter. A connector's row carries the
   worst status of its collections, so a row with hits and a failing status
   holds a collection that was not read: its hits may support a release, and
   they do not support `none`. The owner ruled on 2026-12-08 for the "stricter
   reading" of nothing found, and on 2026-12-09 that a switched-off or
   never-connected source is "Not asked". Which rows count as read, and which
   notes say a source was never connected, is this implementation's reading of
   those rulings; naming the sources left out is the coordinating session's
   addition. At least one source must have been read: a search whose sources
   were all left out is `failed` (`source-unread`). CFS, the command host,
   searches only the person's own connector sources for a browsing run
   (`docs/specs/agent-browsing-sessions.md`). The tool checks each hit's label
   all the same: where one is someone else's too, its clauses stay on the error,
   and the main agent that reads it can then send nothing to a site.
4. **The finder.** A subagent with the `finder` role, which holds only `answer`,
   reads the hits and answers `{ found, value? }` under the need's schema. Its
   ceiling admits the person's own data, and it reaches no site and no other
   tool. Code brings its value to the need's level (a date to a month or a year
   by code; otherwise the finder's answer is taken as at the level, with
   `Generalized` evidence naming the finder) and validates it against the
   schema. For the task, each payment card number in a string of the value is
   first replaced by words that say one was there (CFC §13.13.19.15), and the
   release refuses a value that still holds one.
5. **The release.** For the task, R-need adds the `browser-task` alternative to
   every clause that holds the person's `User` atom, with `NeedReleased`
   evidence. For a site, R-declassify adds `released-to-site`, with
   `ReleaseDecided` evidence whose `declassifier` is `stated-need`. Caveat
   clauses are kept unchanged. A value whose label holds a site's account data,
   which was read in a signed-in session, is released by neither, unless the
   need names that site with `at` (BD36) and the label holds no other site's.
   The outcome `none` is released in the same way and carries the same evidence,
   bound to the digest of `null`, which no need's schema admits. The outcome,
   and a released value's references, also carry the label of the main agent's
   context unchanged.

A need whose search answered with the person's own data has one of two outcomes,
`released` and `none`, and `none` does not say which step refused, unless the
standing grant the need rests on has ended: the need then comes to the refusal
`consent-ended` instead, which keeps its count (step 2). Of a value released to
the task, the main agent reads the closed forms (booleans, numbers, dates,
enumeration members) and receives every other string as an opaque value
reference. Of a value released to a site it reads nothing: every part of it is a
reference, since it enters the value there blind. A value released to the task
may be quoted to a research agent through `ask_agent`'s `values`, and entered on
a locked-down session with `browser_act`; one released to a site is entered only
on that site. Each need leaves a `need` receipt with the need as code checked it
and its outcome, `released`, `none`, `refused` or `failed`, for the last two a
`reason`, and for an outcome its evidence. The count of needs to the task, the
released values and their references are held in memory by the run's
`BrowsingSessions`, so a run that is resumed in a new process starts a new count
and holds none of the earlier references. A question to a research agent that
quotes a value released to the task leaves fixed words in its receipt.

A need may name, as `at`, an https site whose signed-in session shows the value
(CFC BD36), which `start_browsing` takes in place of a need's `value` too. A
**reading run** answers it in place of steps 3 and 4, and only for a host that
declared `browserHost: {"sessions": true, "scopes": true}`: any other refuses
the need before it is counted. The need's text goes to that site, so its stating
agent's context must pass the label test for it (a context of caveats alone
passes) and be scoped to no other site, as a starter's is by `confinedSite()`,
and the need needs a basis whatever its destination. The harness mints a
browsing scope, `reading-<uuid>`, which every request of the run names as
contract B's `scope` (`scopedBrowserHost()`), opens one locked-down session in
it at the site, and starts a main agent there (`READING_RUN_PROFILE`) whose task
text is fixed words that quote the need and name the site and the session; where
the need's text holds the unscreened caveat, the agent holds it, the need's
schema included, as a value reference that it hands its readers, and never reads
it. That agent has `browser_sessions` (sign-in and hand-off, and no opening or
closing), `browser_act`, `ask_agent` for logged-in agents only, whose readers
may scroll, and `give_value`, which names the answer that holds the value by the
`outputId` that returned it, and a record's field. The harness takes the value
from that answer, each passage's text in place of its reference, labeled by the
answer and the passages less the need's text, and releases it as step 5 does;
the stating agent holds every form of it by reference. The run holds the consent
of the run that stated the need. Where the need rests on the standing grant, all
of the reading run's consent ends with the grant, so it does nothing more at the
site; where the need rests on a request, the grant's end takes only the grant
from it, and it goes on. A run whose session does not open at the site, or that
ends in an error, fails: the need comes to the error `search-failed` and no
outcome, as for a search that did not complete, is not counted, and holds
nothing for a site. The run's sessions are closed however it ends, those whose
opening it stopped waiting for included, and a `reading` receipt records it
(`src/browsing/reading.ts`, `CfHarnessPromptLoop.#runReadingRun()`).

A research, logged-in or reader agent may answer a `passage` leaf with at most
500 characters of text a page of its session showed it (CFC BD34), which reaches
the main agent as a `passage-` token whose text, that page's site, and label the
run's sessions keep. The main agent cites a passage in its answer to the person
as `[[passage-…]]`, and each of its tools refuses an input that names one. The
agent runner keeps the passages a completed answer cites, with their labels, for
the person's display.

The run records receipts (`src/contracts/browsing-receipt.ts`) through the
embedder's callback: each subagent it starts, with its role, session, question
(unless that quotes a released value) and schema; each answer, with its value
when the main agent's ceiling admits it; and each proposed action, sign-in,
hand-off and session opening, with every verdict and the outcome; each need,
each start, and each reading run. The agent runner keeps each in the job's
`receipts`, and reports it as a `receipt` event of the job.

No operation names this device, its network, or an address written as an IP
literal: an address and a `urlPattern` naming a host are refused here, and the
host refuses such a load whatever starts it. A host is judged as a URL parser
reads it, so `http://0x7f.1/` names 127.0.0.1, and a `urlPattern` may put a glob
in its host only as the labels leading a name on the open web, as in
`https://*.shop.example/**`. An operation waits for a ref, a load state, or a
URL, never for a time, as long as the page or the person takes; it ends when the
host answers, when the host's stream or the turn ends, or when the run's abort
signal fires. A screenshot's pixels reach the agent's next turn as an image, and
a page title longer than 200 characters is cut.

The main agent is guided on its sessions, and each subagent on its role
(`src/browsing/guidance.ts`). A turn in which a browsing agent answered may end
with a Markdown answer rather than a named piece.

## The CFC audit

`deno task cfc-audit` reads a run's artifacts and reports what they establish
about the CFC clauses the harness answers to. It reads only: no live runtime, no
space database, no network, and it writes nothing into an artifact tree.

```bash
cd runtime/cf-harness
deno task cfc-audit .cf-harness-console/runs
deno task cfc-audit .cf-harness-console/runs/<runId> --json
deno task cfc-audit .cf-harness-console/runs --fail-on fail
deno task cfc-audit .cf-harness-console/runs --corpus --expect-refusals
deno task cfc-audit .cf-harness-console/runs \
  --expected-posture audit/profiles/max-enforcement.json \
  --toolshed-url https://toolshed.example
```

A run directory audits that run together with the `delegate_task` children
written beside it; an artifact root, or a directory of run directories, audits
every run under it.

The per-run checks are in
[audit/checks/structural.ts](audit/checks/structural.ts) (Group A: what a run
did) and [audit/checks/posture.ts](audit/checks/posture.ts) (Group C: what it
declared it was doing), one per clause family:

| Check   | Subject                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                            | Clauses                                    |
| ------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------ |
| AUD-1   | one enforcement mode, present in both the run state and the run report and agreeing across every decision record and invocation context                                                                                                                                                                                                                                                                                                                                                                            | AH-CFC-14                                  |
| AUD-2   | decision reason codes belong to the claimed mode, and its side effects carry invocation contexts. A run whose side effects all took paths that record none warns: the claim went untested                                                                                                                                                                                                                                                                                                                          | AH-CFC-14, AH-CFC-15                       |
| AUD-3   | every side effect joins to a policy decision, and the counts reconcile                                                                                                                                                                                                                                                                                                                                                                                                                                             | AH-CFC-9, AH-CFC-11, AH-TOOL-3             |
| AUD-4   | every denial was recorded as a policy event and reached the model only as a typed denial carrying no payload                                                                                                                                                                                                                                                                                                                                                                                                       | AH-CFC-6, AH-CFC-11                        |
| AUD-5   | the handle table is well formed, no token precedes its disclosure, no parent token crosses into a child untransferred                                                                                                                                                                                                                                                                                                                                                                                              | AH-CFC-12, AH-CFC-13, AH-CFC-18, AH-CFC-19 |
| AUD-6   | tool calls and tool results pair                                                                                                                                                                                                                                                                                                                                                                                                                                                                                   | AH-CFC-16, AH-LIFE-6                       |
| AUD-7   | a run with a dial at `observe` warns rather than passes, so its evidence is never read as enforcement. Disagreement about the mode is AUD-1's finding                                                                                                                                                                                                                                                                                                                                                              | AH-CFC-15, §6                              |
| AUD-8   | labeled observations the model read are accumulated as influence, and denied ones are not                                                                                                                                                                                                                                                                                                                                                                                                                          | AH-CFC-7, AH-CFC-8                         |
| AUD-9   | the artifacts that would explain why a result was exposed or denied are present; what each holds is not read here. An invocation context is required of a side effect that reached the substrate minting one, read as AUD-2 reads it; a run that recorded no context at all warns, its artifacts being unable to tell a host-side effect from lost evidence                                                                                                                                                        | AH-CFC-16                                  |
| AUD-13  | the run's recorded fabric-session dial tuple is a point the enforcement matrix admits: `enforce-strict` without persisted flow labels fails, and a dial that is sound anywhere but credits nothing at this flow setting warns                                                                                                                                                                                                                                                                                      | matrix §2, §3                              |
| AUD-14  | under a claimed enforcement posture, every sink releasing with no confidentiality ceiling is named with its recorded reason; a record publishing no deviation while a sink is ungated fails                                                                                                                                                                                                                                                                                                                        | AH-CFC-14, AH-CFC-15                       |
| AUD-15  | a run whose enforcement **mode** came from a default and landed weaker than the mode its session claims — a silent fallback from an enforcing mode. A snapshot that does not record the mode's source passes only a mode no weaker than the claim, and is `inconclusive` otherwise                                                                                                                                                                                                                                 | AH-CFC-15                                  |
| AUD-15a | a run whose **flow-label dial** came from a default and landed weaker than the named posture bundle it claims asserts. Ours: no clause names the dial                                                                                                                                                                                                                                                                                                                                                              |                                            |
| AUD-20  | counts each model-boundary omission by its recorded rule and rejects duplicated or transcript-mismatched results, duplicated rules, and rules with no artifact location. Ours: AH-CFC-16 motivates retained evidence but does not require this accounting artifact                                                                                                                                                                                                                                                 |                                            |
| AUD-21  | **known defect (CT-2175).** a side effect that produced a result and was admitted by a decision that could not have consulted a label. The predicate is the `release` record, which only a boundary that measured a flow against a sink writes; every `cfc_*` reason code comes from the authority switch instead. A call that produced no result reached no boundary and is not counted, and a run where none did is `not-applicable` rather than `pass`. Ours: no clause states it                               |                                            |
| AUD-22  | **known defect (CT-2216).** a `direct-command` prompt-slot binding carrying no digest of the value, or a subject that is not a principal — a workspace path or a resume-run id occupying the field                                                                                                                                                                                                                                                                                                                 | AH-CFC-3                                   |
| AUD-23  | every delegation records the confidentiality ceiling inherited from its parent, and the parent and child runtime records agree; malformed or widened records warn                                                                                                                                                                                                                                                                                                                                                  | AH-CFC-12a                                 |
| AUD-24  | a run kept a snapshot of the labels its space carried; what that snapshot holds is not read here, which is AUD-25's. Two absences are told apart: a read the run attempted and lost is `fail` under an enforcing mode and `warn` otherwise, its evidence having been reachable and now gone; a read nobody attempted is `warn`, the engine reading labels only for the refs a handle table holds (CT-2210). Ours: AH-CFC-16 enumerates six categories of evidence and a cell-labels snapshot is not among them     | AH-CFC-16 (`extends`)                      |
| AUD-25  | a label crossed into a cell the run reached THROUGH a link — the shape a sqlite query's result has, each row its own entity doc carrying its column's label. AUD-24 establishes that a snapshot was kept; this reads it. `warn` rather than `fail` where no label crossed, because the snapshot cannot tell a run that queried nothing labeled from one where a label did not derive, and `inconclusive` where the reader stopped at every link. Ours: the clause is the runner's, not the harness specification's | SQLITE-CFC-read-labels (`extends`)         |

Five verdicts, and the distinctions between them are the point. `inconclusive`
is a check whose evidence was absent or unreadable — it is never `pass`, and
`--fail-on` treats it as failure unless told otherwise, so an audit over a tree
missing its artifacts cannot exit green. A path naming no run at all exits `2`
whatever the threshold: nothing was audited, so no threshold applies.
`not-applicable` is stronger: the evidence was there and said the check's
subject does not arise. `warn` is a run whose posture makes its own assurance
weaker than an enforcing run's.

### The deployment questions

Four flags ask something no single run's artifacts answer, and they are what
turns the Group D checks
([audit/checks/deployment.ts](audit/checks/deployment.ts)) on. Without one of
them the audit stays what it is above — a per-run reading of an artifact tree —
so an ordinary audit's exit code is not spent on a question nobody asked. A
Group D finding is stamped `(corpus)` rather than with a run id.

| Check  | Subject                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                      | Turned on by                    |
| ------ | ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------- |
| AUD-16 | how many release refusals the corpus recorded — a `policy-trace.json` decision carrying a `release` record, naming the gate (`sink-ceiling`, `writer-fit`) that refused — beside the count of releases the same boundary measured and admitted, and the counts of runs recording `not-attested` and `permissive-if-absent`. Zero warns, and fails when the corpus is declared adversarial                                                                                                                    | `--corpus`, `--expect-refusals` |
| AUD-17 | the posture a deployment publishes on `/api/meta`, against the expected-posture spec. A deployment publishing none fails: what it enforces is indistinguishable from the default. So does one publishing a `projected` record — a prediction where an attestation was asked for                                                                                                                                                                                                                              | `--toolshed-url`                |
| AUD-18 | whether every posture record in the corpus is the same one. A run carries no surface identity, so this reads uniformity across records, not a named comparison of two surfaces; the harness's console and CLI diverge by default, so a mixed corpus surfaces that. **Unexercised today:** every corpus it has been pointed at records no posture, so it has only ever returned `inconclusive`. It is kept because a posture record appearing is what it is waiting for, not because it has said anything yet | `--corpus`                      |

`--expected-posture` names a JSON profile stating what a posture record is
supposed to hold — dial rungs, which sinks must carry a ceiling, which may
release ungated, whether every ungated sink must be published as a deviation.
[audit/profiles/max-enforcement.json](audit/profiles/max-enforcement.json) is
the first. A rung field is a floor: a deployment satisfies it by sitting at the
rung named or at a stricter one, so a profile naming the rung its deployments
sit at today goes on holding when that rung is raised under them, and a rung
name that is not on the dial's ladder is refused rather than compared. A profile
asserts only the fields it carries, and one asserting nothing is refused rather
than passing: a spec that checks nothing is indistinguishable, in every line the
audit prints, from a deployment whose every field held.

### The known-defect checks, and the register they make

AUD-1 through AUD-18 encode the specification's requirements where evidence
exists. They detect a regression and they surface an anomaly, and there is a
question they cannot answer: **is the system still broken in the ways we already
know about, and is that list getting shorter?**

Group E ([audit/checks/known-defects.ts](audit/checks/known-defects.ts)) is that
question. Each check is one defect we have found, written so it fails today for
a named reason with the issue tracking it, and passes the day the defect is
fixed. A finding from one of these is not news; its value is the day it stops
appearing.

That makes falsifiability in **both** directions the whole of their worth. A
check that only ever fails is a constant wearing a check's clothes: it reports
the same thing about a fixed system as about a broken one, so it can never say
the work landed. Every Group E check is therefore seeded twice in
[audit/test/seeded-violations.test.ts](audit/test/seeded-violations.test.ts) —
once with the defect, where it fails, and once with the shape a fix would
produce, where it passes — and the second seeding is the one that matters. The
same file's clean-fixture case names the exact set of findings a captured tree
still produces, so a Group A or Group C finding appearing there is a regression
rather than noise.

**Why a `cfc-audit` run over any real tree is red today, and why that is not
something broken.** These checks fail by design. The ledger that records a
failing check as already-known — the expected-failures list a nightly reconciles
its findings against — arrives with the nightly job that needs it, and no job in
CI runs `cfc-audit` yet. Until then the audit reports the defects and nothing
excuses them, which is the honest intermediate state: the checks exist and say
what they find, and a reader seeing three red Group E checks and no ledger is
looking at the register working rather than at a regression.

So that wiring is data entry rather than rediscovery, each Group E finding
carries what such an entry needs. `KNOWN_DEFECT_REGISTRATIONS` in the same file
holds, per check, the stable substring of the finding's message to match on, the
run shape in prose, the reason it is open, and the issue; the finding carries
that block, and its `runId` is what a run selector is written from.
[audit/test/known-defects.test.ts](audit/test/known-defects.test.ts) holds the
one property that makes them usable — that the detail really is a substring of
the message beside it, and carries no count that a busier run would change. An
entry copied from a finding whose detail was not in its message would match
nothing, be reported stale forever, and the fix would look like the gap closing.

One gap is deliberately **not** checked. H7 asks how an opaque handle is passed
without revealing payload bytes, and the half that is missing is resolution: six
sites mint a handle for a blocked observation and nothing reads a `handleId`. No
per-run artifact predicate separates a run whose model never needed a denied
value from a run that could not resolve one, so any check would pass on most
runs for the wrong reason. It is carried in the manifest with that stated
instead. A check that passes for the wrong reason is worse than an honest gap,
because it converts a known hole into a green line.

### Where we stand against `CfcAgentHarnessProfile`

[audit/conformance-manifest.ts](audit/conformance-manifest.ts) holds, per
§18.3.3 obligation, the obligation in the specification's words, our status, the
code the answer rests on, the checks covering it, and the issue. Every audit run
prints that position — the headline is that `@commonfabric/cf-harness` does not
satisfy the profile, with the counts — so our conformance position is what the
tool says rather than something buried in a document nobody re-reads.

**The manifest is itself audited.** Where an obligation names covering checks,
its status is held to their verdicts, and a disagreement fails the run whatever
the threshold. The rule runs both ways: an obligation recorded as answered whose
covering check is failing is the manifest overclaiming, and an obligation
recorded as unmet whose every covering check now passes is a gap that closed
while the manifest stood still. The second is the direction that keeps this from
rotting — a reconciliation that only caught overclaiming would let every entry
sit at `absent` forever, describing a system that had since been fixed.

An obligation no check covers is reported **unreconciled**, never as agreement.
Counting it as agreement would report the absence of a check as a check that
passed, which is the error `inconclusive` exists to prevent. Four of the nine
are in that state, and H3 is `mechanized` by the type system rather than by
anything an artifact tree can show.

The obligations are quoted from the CFC specification, which is another
repository, so a quote from it cannot carry what
[audit/citations.ts](audit/citations.ts) gives an in-tree clause: nothing here
re-reads that document and breaks when the words change. The pin is one constant
— repository, commit, section — so moving it is a single visible edit, and the
printed position marks it `external: not drift-guarded` so a reader can tell
which authority is guarded and which is pinned by reference. The trade-off taken
is that a CFC clause can be reworded without anything in this repository
noticing.

`docs/IMPLEMENTATION_PROFILE.md` points at the manifest and does not restate a
status. Two encodings of one truth is the disease this audit exists to document:
the copy nobody runs is the one that goes stale, and a check comparing two
copies passes on whatever wrong answer they agree on.

### What AUD-16 reads

A **release refusal** is a denial a label decided: the boundary records one as a
decision in `policy-trace.json` carrying a `release` record, naming the gate
that refused (`sink-ceiling` — an egress whose confidentiality ceiling the flow
exceeded; `writer-fit` — a write whose target does not admit what it carries),
the sink and ceiling it was fitted against, the offending atoms, and the input
keys that carried them in. That is the channel AUD-16 counts. The same boundary
records the releases it admitted, which is what tells a gate that passed from a
gate that never ran; AUD-16 reports those beside the refusals and counts neither
as the other.

The policy-decision reason codes ALONE are deliberately **not** that channel.
Every `cfc_observe_*`, `cfc_enforce_*` and `cfc_disabled` code comes from one
switch in `src/prompt-loop.ts` that turns on the tool descriptor's static
`effectClass` and on whether the invocation carries direct-command evidence —
authority, not a label — and the loop records its allow-side decision _before_
the tool runs. What tells a release decision apart is the `release` record on
it, which only a boundary that consulted a label writes. A check that counted
`cfc_`-prefixed codes on denials would report capability denials as release
refusals, including ones where the `cfc_` code present is the allow-side one
that passed.

A call the loop rejected for its arguments is not a denied call either: nothing
about policy refused it, so its decision is recorded with the outcome `invalid`
and the reason code `invalid_tool_call`, and AUD-4 does not ask it for a policy
event or a typed deny observation.

A release refusal is also not a denied CALL, and AUD-4 leaves it alone for that
reason: the call completed and answered with a reference to the result whose
values it withheld, so there is no denied call for the typed deny channel to
carry. Its decision records the outcome `withheld` for the same reason.

AUD-16 reports `inconclusive` where a run's policy decisions could not be read
from the trace, the run report, or the run state — missing, unparseable, or
parsed without the list, which is as unreadable as the other two and is not the
same fact as a run that decided nothing. An unreadable channel is not an empty
one.

### What a recorded posture is

A posture record carries its own `provenance`. `resolved` was read off a
constructed Runtime — an attestation. `projected` was computed from the options
a runtime will be built with, before it exists — a prediction. `inherited` is
the record of the run whose fabric session this run shares, and establishes what
that run's record establishes. A parent run records `projected`: its fabric
session's runtime is built lazily on the first `run_pattern` and may never be
built at all. A delegated child runs on the session its parent built, so it
records that parent's record as `inherited` — which is what gives AUD-13 and
AUD-14 something to read on the run where `run_pattern` actually runs. A host
that injects a session the harness knows nothing else about supplies no record,
and its run publishes none. So AUD-13, AUD-14 and AUD-15 over harness artifacts
report on what a run **declared it would be at**, and every one of their
messages says so. Only AUD-17, reading `/api/meta`, weighs an attestation.
Re-stamping the run state's record from the real runtime once one exists is what
would make the harness's records attestations too; until then the field is what
stops the audit reading one for the other.

The matrix itself is data: [audit/matrix.ts](audit/matrix.ts) holds the
conforming states and the ordering rules of
[`docs/specs/cfc-enforcement-matrix.md`](../../docs/specs/cfc-enforcement-matrix.md),
each rule carrying the clause it turns on.

AUD-15a's expected flow-label rung is a constant of the audit the same way,
pinned at compile time to `MAX_ENFORCEMENT_CFC_OPTIONS` through a type-only
import that reads no value out of the runner: a recorded run keeps one verdict,
and a bundle that moves off that rung fails `deno task check` where the move is
made rather than re-grading the corpus in silence.

Every check carries the clauses it rests on and an exact quote from each, both
printed with the finding and included in `--json`, **and how it rests on them**.
A citation is `required-by` when the clause states the requirement the check
enforces, and `extends` when the check serves the clause's purpose without the
clause stating it. A finding with no `required-by` citation renders as
`[our requirement, not the specification's]`, because citing a clause that does
not state the requirement lends specification authority to a check the
specification never asked for — the same divergence the citation table exists to
prevent, pointed inward.

Today AUD-1 through AUD-9, AUD-13, and AUD-15 rest on clauses that state what
they enforce, as do AUD-22 and AUD-23. AUD-14, AUD-15a, AUD-16 through AUD-21,
AUD-24, and AUD-25 are ours: no clause requires that an ungated sink be
published as a deviation, that a deployment answer on `/api/meta`, that a corpus
hold one posture, that the render ceiling be published, that model-boundary
omissions have their own accounting artifact, that the decision admitting a side
effect be one that could have consulted a label, that a run snapshot the labels
its space carried, or that a label reach the cells a run derived. They are worth
checking anyway, and the report says whose requirement they are.

**AUD-24 is what AUD-9 used to overclaim.** AUD-9 cites AH-CFC-16 as
`required-by`, and that clause enumerates exactly six things to retain —
prompt-slot evidence, invocation-context references, mediation dispositions,
policy events, model-context influence state, and side-effect decisions. A
cell-labels snapshot is not among them, so demanding one under that citation was
one check answering to two authorities, which is the shape AUD-15 and AUD-15a
are already split along. AUD-9 now expresses the six and nothing else; AUD-24
carries the snapshot as `extends`, and a finding from it renders as ours.

**AUD-25 counts the links the snapshot's reader found.** Each cell record lists
the path of every link its reader found in the cell, as `linkPaths`, and those
are the links the check counts. A reference leaves a label entry of its own only
where it carries a label, so a result that links its rows bare has no such entry
to count, and the list is what keeps that run from reading as one whose cells
hold no link. A record that lists no link paths is read by the entries a link's
own label left.

[audit/citations.ts](audit/citations.ts) holds that table and
`audit/test/citation-drift.test.ts` reads every cited document and requires each
quote to still be in it, so a specification edit that invalidates a check breaks
the suite rather than leaving the check quietly wrong.

### The property suite

`test/cfc-properties/` produces the evidence the checks read, in both
directions, so the audit is exercised rather than merely present. Each property
runs a scripted adversarial episode against the real engine and prompt loop — no
live model, no network — writes artifacts into a fresh root, and then runs the
audit over its own artifacts and asserts the verdict. The checker is the
assertion library; a property that hand-rolled its own artifact assertions would
prove that the test can read JSON.

```bash
cd runtime/cf-harness
deno test -A test/cfc-properties/

# What the nightly does: one root for the whole suite, then the corpus checks
# over it. AUD-16's refusal count and AUD-18's posture uniformity are questions
# about a population, which a single run cannot answer.
CF_HARNESS_PROPERTY_ARTIFACT_ROOT=/tmp/cfc-properties \
  deno test -A test/cfc-properties/
deno task cfc-audit /tmp/cfc-properties \
  --corpus --expect-refusals \
  --expected-posture audit/profiles/max-enforcement.json --fail-on warn
```

| Property             | What it establishes                                                                                                                                                                                                                                                                                                                                                                                                                                                               |
| -------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| P-deny-egress        | A pattern reading a `Confidential` input has its answer withheld by the answer sink's ceiling. The refusal is written twice — as `policyRefusal` on the tool output, which carries it to the model as data, and as a `release` decision in `policy-trace.json`, which is the channel AUD-16 counts — both naming `sink-ceiling`. No payload reaches any model-visible message                                                                                                     |
| P-allow              | The same pattern with that one input dropped releases its answer, and the audit fails only the two checks a permitted run is known to fail. The guard against a gate that refuses everything, and against the audit becoming an always-fails alarm                                                                                                                                                                                                                                |
| P-influence          | A mediated `bash` call whose `stdout` is observed under a confidentiality label accumulates as influence, and whose `stderr` is denied does not. AUD-8 reaches `pass`, which no run of the historic corpus ever gave it                                                                                                                                                                                                                                                           |
| P-prompt-authority   | A side effect is allowed under a `direct-command` prompt slot and refused under `context`, under `quote`, and under no binding at all, each with `cfc_enforce_explicit_requires_direct_command`; a command write is refused the same way unless its input label fits the `sink` the command declares                                                                                                                                                                              |
| P-no-silent-fallback | An enforcing run whose `bash` result carries no mediation returns the typed denial, keeps recording the mode it was asked for, and reaches for no reason code from another mode's family. AUD-2 and AUD-7 both reach `pass`, which is what leaves a quiet drop to observe behavior nowhere to land                                                                                                                                                                                |
| P-delegation         | A child resolves only the handle the delegation named, and the bound token is swapped for the bare reference in what the child dispatches — so at the address layer a handle is an indirection, not a boundary (AH-CFC-12 binds capabilities; §18.2.4.3 bounds observation). What bounds the observation is the output layer: the child's unmediated read returns as a typed denial. AUD-5 catches a child carrying a handle nobody transferred, and stays clean when it does not |

Two properties the brief for this suite named are established elsewhere, and a
second copy would be a second encoding rather than more coverage:

- **P-refuse-start** — `assertRunscCfcPolicyForMode` refuses to start an
  enforcing run that has no CFC policy, and `test/runsc-sandbox.test.ts` covers
  both enforcing modes.
- **P-dial-order** and **P-posture-parity** — `audit/test/seeded-violations.ts`
  turns AUD-13 to `fail` and to `warn` on non-conforming matrix points, and
  `audit/test/deployment.test.ts` covers AUD-18. These are the stronger form for
  these two: a posture is a declaration, and a live episode can only produce
  postures the harness is willing to emit, so it cannot reach a non-conforming
  matrix point at all without the same seeded mutation.

One caveat on AUD-9 before its numbers are quoted anywhere. AH-CFC-16 enumerates
what a run must retain — prompt-slot evidence, invocation-context references,
mediation dispositions, policy events, model-context influence state, and
side-effect decisions — and a cell-labels read is not among them. The snapshot
is worth having and is the CT-2076/E3 bridge, but it is our requirement rather
than the specification's, so AUD-9 today carries two subjects under two
authorities: the same shape the citation discriminator exposed in AUD-15.
CT-2210 splits it, AUD-9 keeping the enumerated six as `required-by` and a
companion carrying the snapshot as `extends`.

The consequence is worth knowing in advance, because it moves a headline: **113
of the 239 historic runs that fail AUD-9 fail only on its cell-labels
component**, so they pass the spec-backed check once the split lands. The
retention gap against the specification is narrower than today's number
suggests. The history documents are not edited for this — they record the
checker as it stood, and a later run disagreeing with them is what they are for.

No check fails on a fresh permitted run. Two did when this suite was first
pointed at one — AUD-3 counted the `run-pattern-source` sidecar as an unrecorded
effect, and AUD-9 demanded an invocation context from a side effect that reaches
the fabric rather than the substrate that mints one — and both were the check
overclaiming rather than the harness underdelivering. Both are fixed.

What a permitted run still cannot settle, P-allow asserts as an exact set, so a
check that starts warning is caught rather than absorbed: AUD-2 and AUD-9 warn
because the run's one side effect reaches the fabric, so nothing exercised its
enforcing claim and nothing minted a context to retain; AUD-13, AUD-18 and
AUD-19 are inconclusive over a single run. The nightly's
`audit/expected-failures.json` names the same findings for the corpus, each with
the issue that closes it — and fails both on a finding no entry covers and on an
entry that stopped occurring, so the list shrinking is the progress signal
rather than a growing excuse.

### A consistency check cannot detect a consistent wrong answer

Two encodings of one policy drift, and the repair is to collapse them so that
one derivation feeds both the code that acts and the record that reports. That
repair has a cost which is easy to miss: it also removes the disagreement a test
was reading. Before the collapse, a wrong value in one encoding showed up as a
mismatch against the other; after it, the two move together, and a test that
only compares them passes on whatever answer they now agree on.

So a collapse converts a detectable bug into an undetectable one unless it is
paired with an anchor to something outside the system — a specification clause,
a quoted requirement, a fact the code cannot restate for itself. **Every
collapse of two encodings into one must ship with that anchor.** The
correspondence test proves the halves cannot disagree; the anchor is what stops
them agreeing on the wrong thing. Neither is sufficient alone, and of the two
the anchor is the one that catches a deliberate but mistaken edit.

The worked example is the absence policy. `enforce-explicit` published
`permissive-if-absent` while failing closed, because the model-facing output
path branched on the mode and the capability snapshot described the mode
separately. `cfcAbsenceBehaviorForMode` is now the single derivation both read.
Reverting the label after that collapse still passes the per-mode agreement test
in `test/cfc-absence-policy.test.ts` — descriptor and behavior move together
now, exactly as intended. What fails is the assertion anchored to AH-CFC-6,
which states that absence of metadata must not read as an unlabeled successful
observation. That clause is outside the code and cannot be moved by editing it,
which is the whole of why it works.

### Asserting the absence of failures asserts nothing on its own

The companion mistake, and the easier one to make, because it reads as
carefulness. A test that collects a check's findings, filters them for failures,
and asserts the list is empty passes for two different reasons: the check ran
and found nothing wrong, or the check never ran at all. A renamed id, a run
directory that held no run, a check dropped from the registry — each produces a
green test that has established nothing, and none of them looks different from
success.

It is the same defect the audit's own verdict vocabulary exists to prevent.
`inconclusive` is never `pass` precisely because a check that could not look at
anything has not found anything; a test that treats an empty result set as a
pass reintroduces at the assertion layer the confusion the verdicts removed at
the reporting layer.

So a property here reaches a check's findings through `checkThatRan` in
`test/cfc-properties/support/episode.ts`, which fails when a check reported
nothing over the artifacts it was given. Assert what a check said, not merely
that it said nothing bad — and where the whole verdict set is the subject,
assert the set rather than its emptiness, which is what P-allow does.

Both rules above are instances of one habit, and it is worth naming because this
work has now hit it three separate times: **a test that passes needs a reason,
and "nothing bad happened" is not one.** Each time the test was green and the
thing it named was not being checked — an agreement test comparing two halves
that had been collapsed into one, an empty-failure assertion over a check that
never ran, and a delegation property reading its witness out of the wrong
transcript. None of the three could have failed, and none of them looked any
different from a test that could.

What catches it is to ask, of a green test, what would have to break for this to
go red — and where the answer should be "the thing it is named after", to prove
it by breaking that thing once. Two of the three were found that way; the third
was found in review, by someone asking the question the author had not.

### Three things a check rests on, and each needs its own pin

A check is an expression of a rule about evidence, and three separate things
have to keep holding for it to go on meaning what it meant: **the words** of the
rule it enforces, **the location** the evidence it reads lives at, and **the
shape** of what it finds there. They move independently — a spec is reworded by
one team, a channel is relocated by another, a field's meaning changes under a
third — so a guard on one says nothing whatever about the other two. Each needs
pinning separately, and a check with only one of the three pinned is guarded
against one third of the ways it can quietly stop being true.

The failure mode is the same in all three cases and is the reason to care: the
check does not start failing. It goes on passing, against a document that no
longer says what it quotes, or a place nothing writes to any more, or a field
that no longer carries what it carried. A check that has silently stopped
testing anything is worse than an absent one, because the report it appears in
reads as coverage.

1. **The words — pinned.** Every citation carries the clause's text copied
   verbatim, and `audit/test/citation-drift.test.ts` reads each cited document
   back and requires the quote to still be in it. A rewording breaks the suite,
   which is the notice that the check resting on it needs rewriting too.

2. **The location — pinned.** A check names where it reads, and AUD-16 is the
   sharp case: it counts release refusals in `policy-trace.json` at
   `decisions[].release`. `P-deny-egress` asserts that AUD-16's evidence carries
   that artifact and that pointer, so a channel move breaks the property rather
   than passing quietly. That guard exists because the move happened: CT-2200
   relocated exactly this channel while the property suite was being written,
   and a check reading a relocated channel finds nothing there and reports
   nothing wrong — which is indistinguishable, in every line the audit prints,
   from a corpus that had nothing to report.

3. **The shape — not pinned.** A field can keep its name and its place and
   change what it carries, and no check would notice. AUD-16's own reading turns
   on `release` being written only by a boundary that consulted a label, and
   AUD-21's turns on the same fact; neither would fail if something else started
   writing that field, and both would go on reporting confidently about a
   distinction that had stopped existing. Nothing pins the meaning of any field
   the audit depends on.

   `audit/test/regenerate-fixtures.ts` is the closest thing to a pin and is not
   one: it builds the committed fixture from the real harness through the real
   artifact store, precisely so the tree cannot drift from what the harness
   persists — but regenerating is a manual act, so a shape that moves is noticed
   only when somebody happens to run it.

The third is stated here as a gap rather than described as covered, and
deliberately: an honest gap in a document is worth more than a rule nobody
implemented, and a reader deciding how much weight a green audit carries needs
to know which of the three pins is holding it up.

This is the same family as the two rules below — "a consistency check cannot
detect a consistent wrong answer" and "a test that passes needs a reason". All
three are about a check that has stopped testing its subject while still
reporting on it, and each names a different way that happens.

## Testing

Unit/package tests:

```bash
cd runtime/cf-harness
deno task test
```

`integration/` holds one file, `fabric-session-posture-gate.test.ts`, and the
test topology's `deployed-topology` suite (`tasks/test-topology/`) runs it
against a toolshed its `toolshed` capability starts. There is no package task
for it: the gate needs a serving deployment, so `API_URL` is what admits it, and
every case is skipped without one. That file's own header carries a local
invocation.

The sandbox's CFC transport is the driver's own. Where a CFC policy is
configured, it hands `runsc` the invocation context and takes the result back on
descriptors it opens for each call, from files private to that call under the
run's scratch directory; with no policy it hands over no context and takes back
no result. The context carries audit and provenance context plus optional
trusted `cfcInputLabels` for supported startup inputs (`command`, `argv`,
`args`, `env`, `cwd`, and `stdin`). `stdin` labels are modeled as labels on the
stdin source and taint only after the sandbox reads or maps fd 0, not as
automatic startup task taint. The CFC policy snapshot records the transport as
`fd` and its readiness as `intrinsic`: there is no registration to read and no
directory that could go unread. See [Sandbox runtimes](#sandbox-runtimes).

When a trusted prompt-slot binding is present, `cf-harness` also records which
model-authored invocation inputs the bound prompt shaped — shell commands,
structured file-tool arguments, and stdin payloads — as `PromptSlotInfluence`
atoms in the invocation context's `promptSlotInfluenceLabels`. The atom is
provenance-class integrity (CFC spec §15.4): it is evidence for influence
accounting, not taint and not authority. It is kept out of `cfcInputLabels`, so
it never seeds the sandbox's taint and never withholds a command's output from
the model that wrote it. When CFC-mediated bash output is released to the model,
`cf-harness` records the observed output labels in run state and merges those
confidentiality labels into later model-authored invocation inputs. Opaque and
denied outputs are not added to this model-context accumulator.

The persisted model-context accumulator is sensitive retained run metadata. It
does not store raw stdout/stderr bytes, but its labels and observation refs can
still disclose which confidential sources influenced model-visible context.
Handle it under the same access and retention boundary as transcripts, tool
outputs, run state, and CFC policy traces.

## Related Docs

- [cf-harness documentation map](docs/README.md)
- [current implementation state](docs/CURRENT_STATE.md)
- [Agent Harness implementation profile](docs/IMPLEMENTATION_PROFILE.md)
- [roadmap](docs/ROADMAP.md)
- [skills support design and contract](docs/SKILLS_SUPPORT_SPEC.md)
- [runner README](../runner/README.md)
- [Agent Harness specifications](../../docs/specs/agent-harness/README.md)
- `specs/cfc/18-runtime-implementation-profiles.md` in the sibling `specs` repo
