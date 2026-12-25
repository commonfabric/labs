# Plans

Implementation plans that have not been fully executed. A pending plan is
live documentation: keep it accurate as the work proceeds (check off stages,
record scope changes).

When a plan has been executed or abandoned, it stops being a plan and becomes
a record: archive it to `docs/history/plans/` following the procedure in
[`../README.md`](../README.md).

## Current plans

- [Bring the runtime in line with its layers](runtime-layers/README.md) holds
  fifteen plans for the places where the code and the specifications differ from
  [Runtime layers](../development/runtime-layers.md). Its overview gives the
  order of the pull requests, the open decisions and what to check first.
- [Show a change before the server answers](show-changes-at-once.md) says why
  most presses wait for the server, what a person sees after each step, and which
  controls each step covers.
- [Look up the rows of a filtered list on a page](lookups-in-views.md) counts
  the filters on pages that no index serves and extends the forms that an index
  can serve.
- [Benchmarks for the Rust runtime](benchmarks.md) ranks the benchmarks to
  build after the switch and says how they run, how their timings stay
  comparable, and how a slowdown fails a check.
- [Language and runtime features that patterns in general need](language-and-runtime-features.md)
  finishes rules, model calls, lookups, search and tools for agents, and adds
  bytes, dates and parsers for outside data.
- [What an intention engine needs from the harness](intention-engine.md) says
  what `cf-harness` and the runtime have to do for agents that act on what a
  person wants, first with rules written as instructions and later with checks.
- [Model requests for one tab](session-model-requests.md) proposes a way to
  ask a model about a draft without sharing it across tabs or saving it.
- [Compiled-row cutover](compiled-row-cutover.md) tracks launch decisions,
  the Topics transfer and work to finish after the merge.
- [Publish compiled patterns from main](compiled-row-index-publishing.md)
  tracks automatic repository publication after the runtime cutover.
- [One session process for host applications](cf-session-host-client.md) extends
  `cf session` until the CFS daemon can use it in place of its own Rust client,
  with recovery and relayed review as separate opt-in modes.

- [Improving pattern creation with an evaluation loop](pattern-creation-eval/README.md)
  splits pattern creation at a framework-agnostic spec seam into two evaluation
  pipelines sharing one calibrated judge: one that improves spec generation and
  research from invented situations, and one that starts from fixed curriculum
  specs to improve the runtime's builder prompt, documentation,
  examples, compiler error messages, harness, and pattern language.
- [Skills and MCP servers in the fabric](skills-and-mcp-bridges.md) brings any
  Agent Skill or MCP server into the fabric through an importer at the edge
  that emits only existing records: a wrapper pattern whose verbs are the
  tools, candidate tool descriptors trusted only inside an accepted registry
  snapshot, and labeled text. Review unlocks trust, not use, and lowering a
  tool into pattern code is rewriting one handler.
- [Reviewed skills: trusting a skill's text, not what it reads](reviewed-skills.md)
  lets a skill that a trusted party reviewed work under CFC enforcement. A
  review is a trust statement over the skill's exact bytes, accepted the way a
  connector is. Until calls carry per-call authority, a child whose skill an
  accepted review fully covers keeps the delegating run's binding. Only the
  reviewed bytes are cleared: what the run reads while it works stays treated
  as injectable.
- [Joining a social space lists you in it](social-space-join-as-viewer.md) is
  a stopgap so that a browser host's guests are named on a Loom's roster: the
  host lists its guest through the existing `addParticipant`, and then every
  social-space root, the Loom root, the default app and the FabriChat room,
  exports one `joinAsViewer`. READ link guests, people with several profiles
  and older roots stay as the plan's accepted limits.
- [Unify Weaver Ask and CF harness](weaver-ask-console.md) sequences typed
  callbacks, a cohesive handles module, one session UI for both command aliases,
  and hands-on demo validation across labs, Weaver, and Loom.
- [Release gates without an integrity union](cfc-release-gate-integrity.md)
  keeps one consumed value's evidence from releasing another value's clause:
  the write, sink and display gates run value-intrinsic rules at each location
  an access consumed and the other rules over the join (§5.3, §4.6.3). What
  remains is a specs ruling on the join within one location and the display's
  fit of a cell's stored label.
- [Input requirements on an endorsed computation's arguments](cfc-argument-input-requirements.md)
  refuses a stand-in fed to code a rule endorses, by checking the integrity
  each argument declares against the reads made through it. The declaration is
  taken from the code's own module, not the graph's data, so a rule that guards
  on the identity rests on it. It needs a narrow specs ruling first, and it
  parks a per-item threshold drawn from a policy key.
- [Shuffled test order: what is left to build](test-order-shuffle.md) carries
  the piece the shuffle does not yet have: a shuffle inside the test module
  every test file registers its tests through, reordering the cases inside a file that `deno test --shuffle` leaves in
  place. Its first stage, a scheduled run under the next day's seed a day
  ahead, is built.
- [Security and privacy roadmap](security-privacy-roadmap.md) gives an overview
  of current trust boundaries and the path from runtime security to operator
  exclusion, with remaining work and technical references in an appendix.
- [cf-harness task research and composition](cf-harness-inbox-reliability.md)
  adds a `research` service that reads documentation and indexed source,
  prepares a usable implementation kit for every task, and supports tested email
  components that authors can compose.
- [One way to render Markdown](markdown-rendering.md) brings the three modules
  that render `marked` tokens — the `<cf-markdown>` component, the harness
  console, and CLI terminal UIs — onto one character reference decoder and one URL
  policy, and asks whether the two Lit renderers should share their token walk.
- [Acquiring skills from the open internet](external-skill-acquisition.md)
  splits discovery from acquisition against a public skill registry: the
  registry answers what exists, a digest-verified `.well-known` entry or a git
  commit SHA answers for the bytes, the text loads by handle into a child the
  chooser never reads, and a split-mint provenance mark records where it came
  from without declassifying anything.
- [cf-harness Codex subscription authentication](cf-harness-codex-subscription-auth.md)
  tracks the remaining shipping gates after the core implementation.
- [Hosted pattern authoring](hosted-pattern-authoring.md) sequences the shared
  server operation and the piece menu, Home, and `cf` entry points for changing
  a piece or creating a space from a request.
- [Developer-tooling feedback for hosted authoring](hosted-pattern-authoring-tooling-feedback.md)
  adds a separate, non-blocking way for an authoring agent to report missing or
  defective development capabilities.
- [Ingest channels and the journal sink](ingest-channels-journal-sink.md)
  proposes a minted, bearer-authed inbound endpoint that accumulates what it
  receives as a provenance-marked, append-only log — the shared capability
  behind webhooks, beacons, and any source with no runtime of its own. The host must establish
  provenance independently of the submitted bytes.
- [Integration-test video demos](integration-test-video-demos.md) tracks
  optional CI adoption and further fixture hardening.
- [Durable history of new real test failures and a bounded
  aggregate](durable-new-real-test-failure-history.md) keeps every new real
  test failure the test-selection publisher has credited a test with through
  a bootstrap, a rename, and an outage, and stops the publisher's aggregate
  growing with the age of the store. It is built, and waits for the checks
  its first run after landing answers.
- [Retention and CFC execution provenance](retention-and-provenance.md)
  sequences how long an invocation record is kept and what the runtime knows
  about who caused it — the `AgentActor` mint, trusted ingress, and metadata
  confidentiality. Gated on a CFC review that has not happened.
- [Reading Fabric data](fabric-read-model.md) proposes a consistent way to
  present direct reads and invocation outcomes to callers.

## Concepts not planned for deployment

These documents retain implementation detail for designs that may be evaluated
again. They are not scheduled work and are not dependencies of current plans.

- [Space name registry](space-name-registry.md) describes a possible
  implementation of the DNS namespaces, ASP redirects, registered targets, and
  displayed-name selection in the dormant
  [Common Fabric URL](../history/specs/fabric-urls.md) concept. It remains independent of
  space identity creation.
