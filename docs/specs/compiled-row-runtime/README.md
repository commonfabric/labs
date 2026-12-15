# Compiled row runtime

Status: proposal. Nothing here is built.

This directory specifies a replacement for most of the runtime. A pattern is
compiled to a verified plan. One engine, written in Rust, runs plans on the
server and in the browser. State is typed rows with labels in the row header,
one sequencer per space orders events, only inputs are logged, and a screen is
drawn from templates and row deltas.

The specification is written for a clean implementation. It reuses no code
from the runtime it replaces, keeps no stored format, and runs no pattern
unchanged. Existing patterns are rewritten in the language that
[the pattern language](02-pattern-language.md) defines. The deployment moves
to this engine once, and data is carried for a few kinds of pattern on a
best effort, as [Lifecycle and migration](13-lifecycle-and-migration.md)
describes. Nothing in the design exists to make that move easier.

The reason for a replacement is where the time goes. The profiles on record
attribute about 0.1% of CPU time to a pattern's own JavaScript
([Topic creation](../../history/development/performance/2026-08-topics-create-off-screen.md),
[serving benchmarks](../../history/development/performance/2026-09-25-server-execution-topics-lunch-benchmarks.md)).
The rest is runtime work that exists because the runtime learns what a pattern
is while running it: it walks schemas at each read, records reads to find
dependencies, derives labels from that record at each commit, and stores
derived values and view trees as documents. A plan states all of that before
the pattern runs.

The Contextual Flow Control (CFC) specification stays the authority on what is
allowed. This specification changes where label work happens and how much of
it there is. Each place where it needs a ruling is listed in
[Labels and policy](08-labels-and-policy.md#rulings-needed) with its state:
ruled by the owner, parked for a later milestone, or open. A parked or an
open row does not hold up the build: what depends on it is built as
proposed and marked, and the owner rules on it after the build.

## What is replaced and what is kept

| Part of today's tree | In this design |
| --- | --- |
| `runtime/runner`: cells, the scheduler, traversal, the builder | Replaced by the core ([04](04-core-execution.md), [07](07-queries-views-and-rules.md)) |
| `runtime/memory`: storage, transactions, queries | Replaced by the core's store ([06](06-store-and-commit.md)) |
| `runtime/runner/src/cfc` and the memory package's CFC sources | Replaced by a kernel written from the specification's pseudocode ([08](08-labels-and-policy.md)) |
| `runtime/html`, `runtime/runtime-client` | Replaced by templates, deltas, and the browser host ([09](09-client-and-rendering.md)) |
| `base/ts-transformers`, `base/schema-generator`, as used to lower patterns | Replaced by a new compiler ([03](03-compiler-and-plan.md)) |
| `runtime/piece`, the serving loop in `runtime/toolshed` | Replaced by the server host ([11](11-server-host.md)) |
| `patterns/` | Rewritten in the new language, each against the tests of its original |
| The CFC specification in `commonfabric/specs` | Kept, and the authority |
| `runtime/ui`: the `cf-*` components | Kept, and bound to templates through handles. Most of its source files import `runtime-client`, `runner`, or `html` today. Before any component is bound it is moved onto an interface of handles and services that imports none of them, and the components that exist only to show cells are retired ([09](09-client-and-rendering.md)). |
| `runtime/shell`, `runtime/lib-shell`, `runtime/navigation` | Kept as the application around the engine. The shell loads the WebAssembly build, signs gesture evidence, and draws confirmation surfaces ([09](09-client-and-rendering.md)). Its views import the replaced packages today and are moved onto the browser host. |
| `base/identity`: principals, keys, signatures | Kept as the one identity library, for ML-DSA-65 principals alone. The core verifies with it from Rust, and delegations are specified in [22](22-identity-and-delegation.md). |
| Language-model, blob, and connector services | Kept, and reached as connectors ([10](10-effects-and-agents.md)) |
| `runtime/cli`, `runtime/fuse`, `runtime/state-inspector` | Kept as surfaces, and pointed at the new protocol. The command line is a binary of its own (D35) ([13](13-lifecycle-and-migration.md), [17](17-connection-and-compatibility.md) to [20](20-invocation-and-outcomes.md)). [24](24-surfaces.md) lists what each needs. |
| `runtime/cf-harness`: the agent harness | Kept as a surface: a client with its own key that acts for a person ([10](10-effects-and-agents.md), [22](22-identity-and-delegation.md)) |
| Access-control lists, invitations, and the routes that serve them | Replaced by the member relation and the space instance ([21](21-spaces-and-membership.md), [23](23-sharing-and-invitations.md)) |

## Modules

Each module is one document, written so that a person who knows that area can
review it without reading the others first. The last column says what
knowledge a review needs.

| Module | Covers | Reviewed by someone who knows |
| --- | --- | --- |
| [00 Terms](00-terms.md) | The vocabulary every module uses | Everyone, once |
| [01 Targets and measurement](01-targets-and-measurement.md) | Latency and work targets, how a figure is taken, controls, floors, and the gate | Performance work and the benchmark harness |
| [02 Pattern language](02-pattern-language.md) | What an author writes: types that declare state, handlers, derived values, views, sub-patterns, effects | Pattern authoring and the existing pattern corpus |
| [03 Compiler and plan](03-compiler-and-plan.md) | The compiler, the plan format, the function representation, plan identity, static flow checking, diagnostics | Compilers, Rust, and TypeScript's syntax and types |
| [04 Core execution](04-core-execution.md) | The Rust core: verifier, reference interpreter, executor, fuel, the operation library, the two builds | Rust, interpreters, and WebAssembly |
| [05 Data model](05-data-model.md) | Entities, records, statements, references, identity, scopes, instances, row-owned state, where a value comes from | The data model and how patterns compose |
| [06 Store and commit](06-store-and-commit.md) | SQLite layout, the sequencer, batches, event identity, the log, the memory image, parking, recovery | Storage, SQLite, and durability |
| [07 Queries, views, and rules](07-queries-views-and-rules.md) | Operators, the recomputing evaluator, incremental maintenance, demand, sharing across viewers, rules | The scheduler and reactive evaluation |
| [08 Labels and policy](08-labels-and-policy.md) | Label representation, the kernel, where checks run, observations, row-set reads, writes through references, policy declarations, timing | CFC and the specification |
| [09 Client and rendering](09-client-and-rendering.md) | The browser host, the protocol, templates and deltas, pending events, the first screen, trusted actions | The shell, the renderer, and the component library |
| [10 Effects and agents](10-effects-and-agents.md) | Sinks and connectors, fetch and generation as derived values, dialogs and agents as rules, streaming | Language-model features and the agent harness |
| [11 Server host](11-server-host.md) | The server process: transport, sessions, threads, parking, operations | The server and its deployment |
| [12 Across spaces and servers](12-across-spaces-and-servers.md) | Reads across spaces, mirrors, leases, remote stages, the freshness fence | Multi-space and multi-server behavior |
| [13 Lifecycle and migration](13-lifecycle-and-migration.md) | Schema and plan changes, undo, branches, recovery, the one transition from today's runtime, tools | Pattern updates and operations |
| [14 Verification](14-verification.md) | The tests that define what correct means, the rules every test follows, and the catalog of each module's tests | Testing and continuous integration |
| [15 Search](15-search.md) | Full-text search ranked by relevance, nearest neighbors among embedding vectors, their indexes in SQLite through FTS5 and sqlite-vec, and embeddings | Search ranking, SQLite, and the embedding services |
| [16 Chat extensions: a conformance workload](16-chat-extensions-workload.md) | One workload in full: a chat that holds message kinds and reaction kinds its source does not name, with the scenarios and the counts a run must pass | Pattern authors, and anyone checking that the design composes |
| [17 Connection and compatibility](17-connection-and-compatibility.md) | The server description, features, opening, renewing, and ending a session, client builds and assets, what a client may keep | Protocol evolution and operating a deployment through an upgrade |
| [18 Addresses](18-addresses.md) | The written form that names a deployment, a space, an instance, an export, a row, or a field, its one encoding, and resolution | The command line and links between products |
| [19 Interface and reads](19-interface-and-reads.md) | Describing an instance, reading once, following a view from a client with no plan, and what each reveals | Tools, the agent harness, and CFC's rules on metadata |
| [20 Invocation and outcomes](20-invocation-and-outcomes.md) | What a caller of a verb sends, the states of an event, the parts of an outcome, finding an outcome again | The command line, the agent harness, and services that call verbs |
| [21 Spaces and membership](21-spaces-and-membership.md) | Creating a space, roles, what "the owner" means, the space instance, the end of a space | Access control and the products that create spaces |
| [22 Identity and delegation](22-identity-and-delegation.md) | Principals, devices, profiles, agents, delegations, which principal a delegated session acts as, revocation | The identity package and capability delegation |
| [23 Sharing and invitations](23-sharing-and-invitations.md) | Invitations, redemption, sending into a space without reading it, and what a product builds from them | The products that share spaces between people |
| [24 Surfaces](24-surfaces.md) | A coverage matrix: what the command line, the mount, the inspector, the shell, the agent harness, CFS, and the Weavers each need, and which requirement serves it | Whoever owns one of those surfaces |
| [25 Releases and following](25-releases-and-following.md) | Publishing a version of a pattern, a space that follows a publisher's releases, which principal an upgrade under a follow acts as, what a release may add without an owner, and what carries to a successor | Pattern updates, capability delegation, and CFC's rules on the acting principal and on trust in code |
| [26 The agent harness](26-agent-harness.md) | The agent harness as a program in Rust: its layers, the loop that runs a model and its tools, access to models, the ceiling and the conversation's label, handles, child runs, and durability | The agent harness and CFC |
| [27 Tool providers](27-tool-providers.md) | The interface every tool is behind, who vouches for a result's label, the providers built into the harness, and the protocol by which a program outside the harness supplies tools | The harness's tools, the sandbox, and the products that add tools |
| [28 Harness runs and records](28-harness-runs-and-records.md) | The harness's commands, sessions, the one protocol a caller drives it by, profiles, the worker that serves requests from patterns, and the records a run leaves | CFS, the Weavers, the console, and operations |
| [29 Harness targets and conformance](29-harness-targets-and-conformance.md) | The time and memory the harness itself may take, how a figure is taken, and the kit of tests that decides whether a harness conforms | Performance work and testing |

Dependencies run in one direction. 02 and 03 depend on 05. 04 depends on 03.
06, 07, and 08 depend on 04 and 05. 09 to 12 depend on 06 to 08. 15 depends
on 06 to 08 and 10. 13 depends on all of them. 01 and 14 state what every
module is held to. 16 states no requirement and exercises 02 to 09.

17 to 23 specify the engine as something other programs connect to. 17
depends on 09 and 11. 18 depends on 05 and 17. 19 and 20 depend on 03, 08,
09, and 18. 21 depends on 06, 08, and 20. 22 depends on 11, 12, and 21. 23
depends on 21 and 22. 13 depends on these as well. 25 depends on 08, 12,
13, 21, and 22. 24 states no requirement and maps each surface's needs
onto 09 to 23 and 25.

26 to 29 specify the agent harness as a program. 26 depends on 08, 10, 19,
20, and 22, and lists what it needs from them that they do not yet state. 27 depends on 26, and on 19, 20, and 22 for the provider that
reaches the engine. 28 depends on 26 and 27, and on 10 for requests from
patterns. 29 states what 26 to 28 are held to and depends on 01 and 14.

These documents sit beside the specification:

- [The decision register](decisions.md) lists what the owner has ruled,
  what this specification proposes, what is left for the owner to
  decide, and which rulings the CFC specification has to make.

- [The implementation plan](../../plans/compiled-row-runtime/README.md) orders
  the work into milestones and work packages that an agent with subagents can
  execute.
- [Lessons from the compiled relational runtime prototype](../../history/development/2026-12-09-compiled-relational-runtime-prototype/lessons.md)
  records what a first prototype of this design got wrong and what held up.
  Three ledgers beside it hold every finding with its evidence, and each
  module's table of failure modes cites them by entry.
- [Ledger D](../../history/development/2026-12-10-compiled-row-runtime-specification-review/ledger-d-specification-review.md)
  records the findings of two reviews of this specification, which the
  failure tables cite in the same way.
- [Ledger
  E](../../history/development/2026-12-12-compiled-row-runtime-replacement-contracts/ledger-e-replacement-contracts.md)
  records what the runtime being replaced, its tools, and the products around it
  do that modules 17 to 24 and the administration section of module 13 had to
  cover.
- [Ledger
  F](../../history/development/2026-12-13-pattern-updates-in-the-runtime-being-replaced/ledger-f-pattern-updates.md)
  records how the runtime being replaced brings an instance to a later
  version of its pattern and what fails there, which module 25 had to
  cover.
- [Ledger
  G](../../history/development/2026-12-14-agent-harness-inventory/ledger-g-agent-harness.md)
  records what the agent harness being replaced does, where its layers are
  crossed, and how CFS drives it, which modules 26 to 29 had to cover.

## Decisions

These decisions shape every module. A decision marked _ruled_ was made by the
project's owner. One marked _proposed_ is this specification's choice and is
open to review.

| | Decision | Status |
| --- | --- | --- |
| D1 | The engine is one Rust library, built as native code for the server and as WebAssembly for the browser. Hosts carry bytes and hold no meaning. | Ruled |
| D2 | Existing patterns are rewritten. There is no second way to run a pattern, no compatibility with today's stored format, and no compatibility with today's plan or cell identities. | Ruled |
| D3 | The authoring language is TypeScript and JSX. Types declare state. Code uses JavaScript's own methods, and a name is added only where JavaScript has nothing for the job. | Ruled |
| D4 | The language is strictly typed, so that a function can later be compiled and not only interpreted. The interpreter is the default and the oracle. | Ruled |
| D5 | The system mints every identity. An author declares no key and builds none. | Ruled |
| D6 | A reference designates and carries no rights. What may be written is decided by integrity at commit, with requirements that the field, the reference, or the recipient's input can state. | Ruled |
| D7 | Any field may be stored, computed, or kept elsewhere, and a reader does not declare which. The engine knows per column before it reads a row. | Ruled |
| D8 | A sub-pattern applied per row is one plan. Its state is a relation that references the owning row. | Ruled |
| D9 | The CFC kernel is written in Rust from the specification's pseudocode, under the correspondence procedure, and not ported from the existing implementation. | Ruled |
| D10 | SQLite is the only storage engine. The engine adds no storage format of its own. | Ruled |
| D11 | An evaluator that recomputes from current rows defines every view. Incremental maintenance is added per operator where a count of work shows the need. | Ruled |
| D12 | A run has one branch label, which only grows. Every observation a caller can make carries a label. | Ruled |
| D13 | A person's gestures are delivered without a per-pattern cap, with a bound per principal. Input a machine paces stays capped. Deltas to cleared viewers are released on a frame tick. | Ruled |
| D14 | A derived value may issue only an effect that is safe to repeat. An effect that changes the outside world leaves from a handler's commit. | Ruled |
| D15 | The server host is its own Rust process. Services that are not about spaces stay where they are and are reached as connectors. | Ruled |
| D16 | The compiler is a Rust crate beside the core and outside it. It runs in a tool, in the server's process, or in a child process of the server, and it is not trusted. The plan verifier in the core is what an installation trusts. | Ruled |
| D17 | Work proceeds one end-to-end slice at a time, with controls and floors recorded first, and no latency is reported for a slice before its meaning tests pass. | Proposed |
| D18 | The compiler checks flows statically and reports a forbidden one at the write, with the reads that caused it. The kernel gives the verdict, the check at run time stays, and a refusal at run time is explained from the same source locations. The check is built in the language lane and reports on patterns running on today's runtime first. | Ruled |
| D19 | The deployment moves to this engine once, with every space at the same time. Data is carried for a few kinds of pattern the owner chooses, on a best effort, by a tool that is an ordinary client. Nothing in the design exists for the move, and the deployment does not move back. | Ruled |
| D20 | All instances of a pattern in a space run one version of its plan and are upgraded together. | Ruled |
| D21 | Full-text search ranked by relevance, and nearest-neighbor search among embedding vectors, are part of the engine. Both are kept in the space's SQLite file, through FTS5 and the sqlite-vec extension compiled into the core, and both return exactly what their plain JavaScript definitions return. | Ruled |
| D22 | A client and a server decide whether they can work together by named features, and by the format and execution profile a plan states. No protocol version number is compared, and a deployment retires a client by requiring a feature. | Proposed |
| D23 | Every tool, agent, and service is a client of the one protocol a browser uses. A client with no core is sent rows and no plans. There is no second path to read or to write, and no message writes a field by its address. | Proposed |
| D24 | An address is one written form with one reader and one writer in each language. It designates and grants nothing. Its authority locates a space and is no part of any identity. No address of the runtime this replaces resolves. | Proposed |
| D25 | A client finds things through what patterns export and through a space instance with a fixed interface. The server has no interface for queries a client composes, and no listing of spaces. | Proposed |
| D26 | A space is created by a genesis its creator signs. Its members are a relation in the monotone plane, its owners are equal and at least one, "the owner" in every module means any of them, and it is administered by verbs of its space instance. No principal has a role by configuration. | Proposed |
| D27 | A device represents its person, and its session acts as the person. An agent or a service acts for a principal under a delegation that narrows the issuer's access (D33). A profile acts as itself through its person. | Proposed |
| D28 | The engine's primitives for sharing are a role, a grant, a delegation, an invitation, and a role that sends without reading. Offers, inboxes, rosters, lists of spaces, and meeting rooms are protocols of products, and the engine names no product. | Proposed |
| D29 | A save may carry a condition on the revision of the lineage it changes, tested at commit. It is separate from the claim about the compiled plan's hash. | Proposed |
| D30 | Every principal and every space is the identifier of an ML-DSA-65 key. The engine accepts no identifier, signature, or binding of an Ed25519 key. | Ruled |
| D31 | The transition carries a principal as the identifier of its bound ML-DSA-65 key and gives a carried profile a new key. It makes carried spaces as an ordinary client, and a home space is created by its person. | Proposed |
| D32 | A pattern declares that a verb admits senders by wrapping its handler's event type in `AdmitsSender`. The compiler writes the requirement into the plan's interface, and the server reserves no name among a pattern's exports. | Ruled |
| D33 | A session that acts for a principal runs its events as that principal, with that principal's integrity, and records the delegate with each event. An agent as the acting principal of its own events is a later step. | Ruled |
| D34 | A pattern test is a module in the pattern language that the pattern compiler compiles and the command line runs in its own process: steps that send to verbs, read exports, and activate rendered controls, with no server process, no browser, and no JavaScript engine. Tests in a browser are the repository's tests of the engine client and the shell. | Ruled |
| D35 | The command line is a binary in Rust on a client library in Rust, separate from the command line of the runtime this engine replaces, and takes its name at the cutover. The agent harness, the mount, and the shell keep the TypeScript row client. | Proposed |
| D36 | One connection carries several sessions, each opened by its own proof and each one principal, so a client acts as a person and as the person's profiles on one connection. | Proposed |
| D37 | A person may let a profile read as the person, by a delegation from the person to the profile. What is read keeps the person's label, and nothing is written as the person. It holds in every deployment, and a scope finer than a delegation's scope states is left open. | Ruled |
| D38 | Data that the runtime this engine replaces wrote with no label is governed by its space when it is carried. Whoever may read the space reads it, and whoever may write the space writes it. The transition adds no label to it. | Ruled |
| D39 | A pattern's later versions reach a space as releases that the pattern's publisher signs and a space's owner follows, per lineage and per space. Any session of an owner records a follow, an agent's included. The server installs a release on an occasion, with no session sending it. The upgrade acts as the owner who recorded the follow, with the publisher and the release in its record, and the follow goes on when that owner leaves. | Ruled |
| D40 | A release under a follow is installed whole, whatever it adds: a publisher that an owner follows is trusted for the lineage's code as an owner is. What each release adds is recorded and shown to owners. | Ruled |
| D41 | A grant carries to a successor by the identifier it names or by a succession statement. A release statement is a succession statement, and a follow names the publisher for its owners' statements. | Proposed |
| D42 | A deprecation may hold a replacement map. The map of the publisher a space follows takes effect as a release does and carries sink bindings, verbs in delegations, and statements by hash to the pattern that replaces another. No instance and no row moves. | Ruled |
| D48 | The agent harness is a binary in Rust on the engine's client library and label kernel, in the layers of [module 26](26-agent-harness.md). Its loop names no tool, every tool comes from a provider, and one protocol serves every program that drives it. It replaces `runtime/cf-harness` and `runtime/agent-runner` at the cutover, and CFS changes at the same time, with nothing kept compatible across it. This replaces the last sentence of D35 for the agent harness, and the ruling of 2026-12-13 that the harness stays a Deno program. | Proposed |

## Conventions

- **Requirements** are numbered per module, as `LANG-12` or `STORE-4`, and
  each is a statement a test can check. They are written as statements of what
  the system does.
- **Tests** are numbered per module with a `T`, as `T-STORE-3`.
  [Verification](14-verification.md) states the tests that span modules and
  says in which milestone each module's tests are written.
- **Evidence** is cited by ledger entry, as `B-076` or `C-012`. The ledgers
  are part of the lessons record: `A` holds what the prototype's own
  documents say, `B` what its reviewers found, and `C` what a further review
  measured. `D` holds what reviewers of this specification found, `E`
  what the runtime being replaced and its clients do that this
  specification had to cover, `F` how that runtime updates the
  instances of a pattern, and `G` what the agent harness being replaced
  does. A
  module's table of failure modes says, for each failure, which
  requirement prevents it, which test finds it, and which entries show it
  happening.
- **CFC.** No module states a rule about what CFC decides on its own
  authority. Such a rule is cited from the specification by section, or it is
  a row in [Rulings needed](08-labels-and-policy.md#rulings-needed), which
  also records what the owner has ruled. A row with no ruling does not
  hold up the build: it is built as proposed, marked, and decided after
  the build with what was learned.
- **Examples** are invented, as
  [the documentation rules](../../README.md#examples-in-documentation)
  require: a bakery, its orders, flavors, and tasters. An existing pattern is
  named only where it is the thing being specified, such as a workload in a
  benchmark.
- **Code.** Pattern source is shown in TypeScript blocks that are marked as
  illustration, because the language they are written in does not exist yet.
  Data layouts and interfaces of the core are shown in Rust or SQL blocks.
  Every such block is a sketch of shape and not a final signature.
- **Open questions** are listed at the end of each module. An open question
  is something an implementer must not settle silently.
