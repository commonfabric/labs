# A compiled runtime for multiplayer patterns

Build one vertical slice first. Compile a keyed vote and its tally into a typed
query and transaction, run them against the existing space sequencer, and serve
three viewers from the same committed input. The hypothesis is that changing one vote
should cost one keyed write, at most two tally deltas and delivery to the interested
viewers. It should cost zero writes for cards, intermediate cells or rendered
text. A conformance oracle and a paired measurement decide whether to extend
this design to a second pattern.

Keep cells as the interface independently authored patterns compose with. Give a cell a stable
identity, a versioned interface and an authority boundary. A cell need not have
a document, a scheduler action or even an allocated value behind it. Compile
pure computation into demand-driven relational operators and small scalar
kernels. Commit user and system decisions to an ordered log per space. Put a
CFC verifier at every boundary where an observation, write or external effect
becomes visible. The admitted observations and their provenance are part of the
meaning of a program, alongside its result.

This is a proposed execution profile. The [architecture](../why.md),
[current compiler and trust boundaries](../how.md), [operator trust
model](../inverting-the-physics-of-trust.md) and [package layers](../../LAYOUT.md)
give its constraints. The [reactive-runtime conformance statement](../specs/cfc-conformance-statement.md)
identifies the current implementation's coverage. A difference that changes a
CFC decision goes through the [specification correspondence procedure](../development/cfc-spec-correspondence.md),
including the proof, before deployment.

## What the experiment must beat

The scheduler already pulls demanded work and changes subscriptions by delta.
The server already derives shared outputs, supports scoped instances, tracks a
basis for reuse, and accepts intents from speculating clients. Memory already
validates disjoint keyed edits. The proposed saving comes from executing a
whole demanded slice directly over indexed records, sharing its authorized
results, and removing the durable intermediate graph. Keep the current engines
as controls throughout the experiment. [Scheduler](../specs/scheduler-v2/README.md),
[serving protocol](../specs/server-side-execution/README.md),
[conflict granularity](../specs/memory-v2/08-conflict-granularity.md).

Use three local baselines at labs `06c299baa0ad`, on an Apple M5 Max with
128 GiB and Deno 2.9.8, arm64 macOS. Times below measure existing code. Keep
these endpoints when measuring a candidate.

| Workload and measured endpoint | Local result | Where to look |
| --- | --- | --- |
| Three Lunch Poll workers, four options, twelve concurrent recasts, until every client's vote list matches | Mean 979 ms, range 750 ms–1.3 s. Whole process peak RSS 2.69 GiB including setup and all workers. | A separate accounting burst recorded zero rejected commits and zero rolled-back writes across all three clients. Eleven serving cycles averaged 111 ms, with 69.5 ms settling and 21.1 ms publishing per cycle. The component spans sit inside the cycle. |
| Extend and release a temporary watch 30 times while a base watch covers 1,001 documents | Repeating a schema averaged 356 ms (346–365). Distinct schemas averaged 732 ms (698–766). | In separate diagnostics, heap after forced collection grew 0.66 MiB and 1.52 MiB respectively from the warm baseline to cycle 30. Sampled process RSS peaked at 324 and 330 MiB. Both arms ended with one base watch before the cleanup check. |
| Headless mapped render at 11 / 50 / 150 rows, from mounting demand through settlement | Median step times with enforcement disabled and flow labels off were 107 / 278 / 759 ms. The shell posture (enforce-explicit, persist) took 120 / 335 / 796 ms. | At 150 rows both arms recorded 3 runs, 463 document observations and 928 dependencies summed across runs. The work grows in both arms. |

The vote run used an in-process serving harness and worker reconcilers. The
harness lacked a deployment metadata endpoint, so clients used the explicit
server-execution flag and build defaults. It logged dropped speculative events
during the run. Its post-burst settlement and final vote/tally assertions
passed. The timed endpoint can include speculation and precede painted
tallies. Treat serving counts as attribution for the separate accounting
burst. The watch run measures the memory engine in isolation. Its heap samples
are whole-isolate measurements after warm-up and every ten cycles. Thirty
cycles bound this measurement to short-run working-set growth.

For the render sample, discard the first A/B pair and alternate five further
pairs. At 150 rows the disabled arm ranged from 637 to 1,200 ms and the shell
arm from 750 to 927 ms. The ranges overlap. The read counts and the cost in
both arms justify testing a narrower projection. They do not isolate a
per-row cost of CFC. Browser paint, network delay and the proposed runtime are
outside this measurement.

Reproduce the watch run with `V2_QUERY_CHURN_DOCS=1000` and
`V2_QUERY_CHURN_CYCLES=30` in the environment of `deno bench --frozen --no-check -A --v8-flags=--expose-gc runtime/memory/test/v2-query-churn.bench.ts`.
For the burst, set `EXPERIMENTAL_SERVER_EXECUTION=true`,
`CF_LUNCH_POLL_VOTERS=3` and `CF_LUNCH_POLL_OPTIONS=4` and run
`/usr/bin/time -l deno bench --frozen --no-check -A patterns/integration/lunch-poll-vote-burst.bench.ts`.
Run the two [mapped render commands](../development/BENCHMARKS.md#labeled-pattern-test-mapped-render)
with server execution off. Each process uses the same fixture and disables
idempotency replay for timing. Keep correctness replay enabled in the oracle.

Three investigations motivate different controls. Topic creation can widen a
subscription to the entire result graph. The first Topics render can spend CPU
validating and transforming linked documents in the serving worker. A settled
transaction can keep an entire page of closures reachable. Measure rows and
paths visited per edit, CPU in the viewer projection, and surviving heap after
repeated mount/unmount. These are separate mechanisms. [Topic creation](../history/development/performance/2026-08-topics-create-off-screen.md),
[serving view walk](../history/development/performance/2026-11-30-serving-view-walk.md),
[transaction retention](../history/development/performance/2026-08-settled-transaction-retention.md).

## Authoring and execution

Give agents a small, type-checked language with TypeScript-like records, tagged
unions, functions, pattern matching and JSX templates. Its four entry points
are a pure query, an atomic command, a durable workflow and a view. Queries
express indexed joins, grouping, ordered windows, maps and folds. Commands can
allocate objects, edit records, and invoke typed verbs with delegated handles.
Workflows transition on authenticated input records. Views bind keyed regions
and actions to a query. A manifest publishes field and verb schemas, effects,
scopes, policies, resource bounds and persistent field identities. Compiler
diagnostics identify an unsupported construct or a missing interface at its
source. A general-purpose JavaScript program can run at a guest boundary.

Compile ahead of time to a canonical, versioned instruction set. The admitted
binary contains operator plans, branch and loop bodies, constants, templates
and imports by digest. A native interpreter executes checked bytecode over
batch arrays of typed values and interned label references. Start with this
interpreter for scalar kernels. Specialize a hot kernel only if its generated
code refines the same value, observation and failure semantics. Keep the
canonical interpreter available for replay. Bind a reviewed policy or UI
contract to the exact admitted artifact. A source-level review must also
verify the source-to-artifact mapping by reproducible compilation with a
trusted compiler or a checked translation certificate. A small loader checks output from either frontend or
optimizer. It validates types, totality bounds, allowed imports,
handle provenance, scope and effects. Use the existing FabricValue canonical encoding and hash
test vectors at the wire and log boundaries. The trusted interpreter mediates actual
reads and control flow. Stable authored field and child-slot identities survive
optimizer changes. Machine addresses and instruction offsets stay local.

Exclude evaluation of text, ambient module loading, reflection on handles,
prototype mutation, mutable module state, arbitrary asynchronous callbacks,
raw sockets, clocks, threads and unbounded recursion in the core. Iteration
over finite inputs, pure library code, bounded recursion and deterministic
numeric and string operations remain available. Pin ordering, decimal/float
semantics, Unicode tables and library versions. Admit finite positive
recursive queries only with a bounded domain and a monotone fixed-point
operator. Reject other cycles, including ones composed through handles, before
their result can become observable. Commands may contain bounded loops and
read their own writes. Stateful loops over future inputs belong in workflows.
Charge deterministic logical work before optimization so fusion, worker
parallelism and eviction preserve the budget outcome. Keep a failed
evaluation and its resource charge within the trust domain allowed to observe
the triggering facts.

Dynamic composition allocates a child from a typed factory handle selected at
runtime. Its durable identity is the parent's creation event and slot/key. A
pure mapped child instead uses (parent instance, logical slot, stable member
key). Reordering preserves identity. A changing factory binding changes the
implementation through explicit version checks. A structural interface lets
one pattern accept a factory or verb it has never imported. A scoped discovery
query can return several matching offers. The consumer selects according to its
own trust policy. Schema compatibility alone conveys no authority to invoke.

| Pattern requirement | How it runs under this profile |
| --- | --- |
| [Topics](../../patterns/apps/topics/main.tsx) allocates a human topic number, creates a child, adds a board member, and queries ordered cards. | One command claims the next number and creates a typed child and membership. An index on activity and a stable tie-break key serves the first page. The result carries a reference to the created piece. |
| [FabriChat manager](../../patterns/system/fabrichat/manager.tsx) creates a room in another space, catalogs it per user, and exchanges offers and joins. | A space-creation capability installs the room factory and genesis ACL. An idempotent workflow sends a restricted join verb through a recipient's inbox and records each acknowledgment. A received offer and an accepted grant are distinct facts. |
| [Lunch Poll](../../patterns/apps/lunch-poll/main.tsx) keys a vote by profile and option and records a visit with the votes as cast. | Use a scoped equality key for the profile, a conditional write per vote, an incrementally maintained tally and a durable snapshot for the visit. Profile display names can change independently. |
| [Deep Research](../../patterns/apps/deep-research/main.tsx) uses a model dialog, callable web tools, structured results and a refinement prompt. [Chatbot](../../patterns/system/chatbot/main.tsx) accepts a tool collection as input. | A workflow consumes a labeled model reply, resolves its proposed tool within the run's delegated tool table, checks the request, and schedules the next turn on a recorded completion. Limit turns, bytes and spend. Cancellation and refinement are input events. Model text cannot mint a tool or attest its own result. |
| [Shared Tape Lab](../../patterns/showcase/iframe-shared-tape-lab/main.tsx) supplies guest HTML and script, shared annotations and ratings, and per-user playback settings. Its [guest](../../patterns/showcase/iframe-shared-tape-lab/guest.ts) uses an audio clock and animation frames. | Keep audio and animation local to an isolated presentation guest. Bind typed input, state and output ports. Publish a bounded semantic edit such as a rating or a selected tape position. Audio time has no trusted gesture or clock meaning in the core. |

## Authority, observation and convergence

A reference has two parts. The store holds a stable causal identity and a
protected delegation record. The VM holds an opaque typed handle in a table
owned by the current invocation. Entry points receive only their explicit
arguments and manifest-approved service ports. Passing a handle can attenuate
its operations, path, audience, lifetime, scope and further delegation. At a
process boundary the host seals this delegation for the recipient and binds it
to its issuer and revocation generation. The recipient imports it only after
validation. A stale generation or a broken chain fails at use. Equality, when
an interface permits it, consumes both reference-identity labels. Internal
index keys, digests and DIDs cannot be converted into handles by pattern code.
An opaque reference can travel without reading its target. Dereference checks
the holder's right, target authority and CFC for both the reference observation
and the observed target path. See CFC §8.2, `08-02-pass-through-via-references.md`.

Give discovery its own capability. A registry owner publishes typed offers
into an authorized collection, and a client with a lookup port may resolve a
natural key within its namespace. A provider's customer number denotes a key
in a particular connector account. A URL denotes a requested destination for
a network broker. Neither string grants access. A public webhook name routes to
an ingress adapter that verifies the configured sender credential, signature
or bearer proof, binds the account, checks replay and body limits, and mints a
labeled ingress event for its registration. An unauthenticated public ingress
can mint only explicitly public, low-integrity input. Apply the same rule to
identifiers from model output and to ref-shaped JSON. [Webhook ingress](../specs/webhook-ingress/README.md).

Keep authority to reach a value separate from authority to release it. Every
operator consumes observations from a fixed committed cut. Record the path and
class of each value, existence, iteration, identity and dereference read,
including control, failed selections, write destinations and trigger reads as
specified. Track the output's confidentiality as a conjunction of clauses.
Apply the integrity meet for the class of operation. Only hereditary evidence
common to the inputs survives a general transformation as a direct claim.
Exact copies, projections, and endorsed transformations have their own verified
rules. Preserve input witnesses at the field they justify. At a boundary the
verifier uses the acting user's trust closure, the rule's subject and exact
policy artifact, the observed activity and the current authorization state.
Check writer authority and writer fit independently. Exchange is clause-local.
Bind declassification, authority-only secret use and prompt-caveat discharge to
their specific field, purpose, recipient and evidence. Bind every attempted
write, including overwritten attempts, to its journal position.

Fusion can remove intermediate allocation. It must preserve the observable
journal, including selection and provenance of a write or effect. Predicate
pushdown, early exit, common subexpression reuse, and joining across two trust
contexts each need a rule proving equivalent observations and decisions. Begin
with unfused reference semantics, conservative joins and the specified prefix
or span rules. If a proof does not apply, use the reference plan. Author hints
can choose an index but cannot narrow a flow label. Preserve label confidentiality
on reads of policy metadata, diagnostics, and negative results. [Commit
preparation](../specs/cfc-commit-preparation.md), [observation classes](../specs/cfc-observation-classes.md).

### The timing contract

Fix an admitted finite sequence of ingress events, a consistent source cut,
code and policy versions, an observer and its demand. Between events, pure
evaluation reaches a unique finite fixed point or a deterministic bounded
failure. The observer's released values, order, effects and normalized failures
must agree for all internal schedules, batch boundaries, worker counts and cache
states. For two runs indistinguishable at that observer, compare the trace at
the same public delivery windows, allowing only policy-authorized differences.
Quiescence with fixed inputs gives no new invocation, tick, message, or counter
step. This property needs enforcement at the host and at every delivery edge.
It does not establish constant-time hardware or hide traffic from the operator.

- Pure operators cannot observe a rerun, request a wake, emit events, read
  progress counters, race replies or sample time. Internal workers can execute
  independent batches concurrently. No program has shared mutable memory or a
  clock advancing during a computation. Use deterministic order for conflicting
  commands and canonical order for simultaneous inputs visible to a workflow.
- Only a host input starts a new logical turn. Strip timing fields from the
  payload exposed to authored code. Preserve the authenticated envelope's
  timestamp, nonce, event identity and renderer provenance for verification.
  Freeze any allowed handler time to the event's coarse origin instant. Allow
  a small burst of genuine user gestures, then shape sustained delivery over
  roughly one-second windows with a bounded queue. Preserve discrete actions
  in order up to the stated backlog bound and coalesce superseded field edits.
  Aggregate quotas over one causal authority domain, including children,
  streams and tabs it can coordinate. Authored callbacks, network pushes and
  synthetic guest events cannot replenish the human burst allowance.
- A fetch or model node describes a desired request. The broker submits an
  admitted, committed request under one logical identity per generation. Completion becomes a
  labeled external input with a stable request identity. Sample progress and
  stage independent results at shaped boundaries. The core has no awaitable
  response, first-responder race, streaming-token clock or observable queue
  depth. A workflow needing an ordered batch closes it on a declared input
  frontier or coarse deadline. Its next request needs a new authorized step
  and spends the original workflow budget. Charge every descendant command,
  request and tool invocation to that root. Only fresh authorized ingress
  or a separately installed standing schedule can replenish it. This bounds
  feedback through an effect's own result as well as direct recursion. A view
  reevaluation cannot mint a fresh generation. Observe failures, retries, completion *existence*, and
  outbound request timing under the same sink/trigger policy as payloads.
- Partition queues, admission limits and credits by trust domain. Expose only
  authorized deltas through opaque observer-specific cursors. Where a low
  observer can measure service cadence, reserve capacity and send fixed-budget
  frames on public windows, with padding or empty frames as required by the
  profile. Bound input sizes and work before admission. If a deployment cannot
  isolate a fine-clock guest or meet the service envelope, confine that guest
  to data already releasable to its presentation domain and disable the
  stronger timing claim. Treat missed deadlines and resource interference as
  measurements for that claim. A person can observe a screen and an external
  service can time requests it actually receives.

This extends the [timing side-channel requirements](../specs/sandboxing/TIMING_SIDE_CHANNELS.md)
to replicated data, demand, effect completions and guest bridges. It is a
separate obligation from CFC §9.6, `09-threat-model.md`.

## Relations that independent authors can extend

An entity owns its fields. A statement owns a claim about entities. For
example, a bakery and a delivery driver each record that an order belongs on a
route. Each appends a fact to a collection it can write, with its own statement
identity, issuer, predicate/interface version, target and member handles,
optional attributes, policy and provenance. The owner of the route can grant
readers a route reference without granting either issuer write access to it.
Predicates use published schema identities or explicit adapters. Matching two
arbitrary text names would let one issuer impersonate another's concept.

A query needs a handle to the target and handles to the statement collections
it is entitled to search. A directory can supply such collections via offers.
The result is complete **within that named universe and frontier**. The host
can maintain forward and reverse indexes on internal endpoint identities in
each collection. Federation queries the authorized collections and joins their
results. A cross-space index receives data only after the source admits that
transfer. A private personal backlink can live entirely in its issuer's space,
without registering a watch, writing the target, or notifying its owner.
Possession of an object never grants a global list of who referenced it.

Two issuers can support the same `(route, order)` pair. The row identity is
`(issuer, statement)` even when a display groups both claims into one member.
Retraction targets an observed issuer statement and requires authority on that
statement. One issuer withdrawing leaves the other's support intact. Define
multiplicity, ordering and conflict presentation in the query. Joining,
deduplicating, filtering, ordering, taking a page and testing absence consume
membership and selection evidence, including excluded candidates that affect
the answer. A membership claim signed by the driver proves what the driver
said. Accepting it as an official assignment requires the consumer's policy.
Indexes retain support counts and label contributions on insertion **and**
retraction. Where an aggregate lacks an inverse, recompute the affected group.

A public directory and a private notebook are two different source universes.
A query of just the public directory never touches the notebook. A query of
both must account for the private membership even if all order titles are
public. Check labels on the shape of a result, page boundaries, counts,
ranking, empty pages, continuations and deltas. The default is whole-read
refusal with a normalized outward result. A readable-subset query requires a
declared, policy-authorized, audited existence release for skipping, and still
checks the shape of its output. A count over the full set needs all contributor
labels or an explicitly authorized aggregate policy. Never infer the permission
from an index partition. CFC §8.17.1, `08-17-row-set-reads.md`, states “Skip
never applies to a derived output.”

An annotation is a new entity with its own author, fields and lifecycle, plus a
statement linking it to its subject. A typed view can request an order and its
annotations from selected sources. Return independently labeled base fields
and a namespaced list of facets keyed by issuer, aspect and statement. A projection of base
fields alone consumes no annotation query. Reading a note consumes its
own data and link restrictions. A derived sentence that mixes a note with an
order consumes both. A conflict between proposed corrections remains visible
with both issuers. Promoting a correction into the order is a separate command
authorized by the order's owner. An annotation on a text range can refer to a
codec-bound stable anchor, with an explicit orphan state if the range is
removed. This replaces the registry walk and writes to each target's backlink
list with an indexed reverse read. [Annotation](../../patterns/apps/annotation/annotation.tsx),
[backlinks index](../../patterns/system/backlinks-index/backlinks-index.tsx),
[collaborative field anchors](../specs/memory-v2/07-op-views-and-annotations.md).

## A space on disk

Keep one authoritative sequencer per space, a SQLite database in write-ahead
log mode, and transactions that batch logically independent commands. SQLite
already supplies ordering, indexes and atomic recovery. Measure the cost of
changing the unit of work before building another storage engine. Memory v2
stores `commit`, `revision`, a `head` pointer per branch/entity/scope and
periodic `snapshot` values. Its warm read path can use decoded documents. It
also has operation cursors, a currency index, an execution outbox and a blob
store. Change the physical unit for hot reads and the contents necessary to
verify history. [Storage contract](../specs/memory-v2/02-storage.md),
[engine](../../runtime/memory/v2/engine.ts).

| Physical structure | Key, contents and maintenance |
| --- | --- |
| Current state | Cluster by branch, resolved scope, entity, stable field ID and optional member key. Store canonical typed bytes or a chunk pointer, value version, shape epoch, label references and policy version. Pack small fixed fields that are normally read together into one row with separate logical versions. Keep sparse fields and growing collections in separately keyed rows. Update in place at commit. |
| History | Append canonical command and accepted field/statement deltas in one order per space. Include parent roots, read and range witnesses, writer/grant proofs, policy versions, trigger and attempt evidence, and input/output commitments. Store large witnesses once in protected blocks referenced by digest. Keep the preimages needed for authorized replay. A digest alone cannot reproduce an input. |
| Policy and authority | Intern immutable canonical clauses, schema manifests, trust rules and provenance by digest. Key a path's label components by field/member and observation class. Retain referenced manifests atomically. Keep ACLs, scoped delegations, revocation generations, intent attempts, consumption and effect receipts under verifier-only write authority. |
| Indexes | Maintain covering indexes only for declared access paths, with a scoped prefix and stable ordering key. Store existence/selection labels or a verifiable reference to their sources. Track versions of point reads, absent keys and predicate ranges for transaction validation. Tag each rebuild with its schema and caught-up sequence. Use an older correct plan until a new index is complete. |
| Checkpoints | At bounded log intervals store a consistent snapshot of current rows, security state, branch roots and sequence, with a Merkle root and format version. Rebuild a lost index or projection from a verified checkpoint and the suffix. Separate replaceable performance checkpoints from retained history and proof material. |

Resolve `space`, `user` and `session` from authenticated execution context at
every access, including through a handle. A session key includes its principal
and authenticated session identity. Scope is an instance selector. ACL and CFC
still decide every read and write. Propagate the narrowest observed scope,
including control, link hops and demand identity, into memo and output keys.
Crossing to a wider durable sink requires its explicit contract and authority.
Retain per-session durable drafts when their schema requests it. Keep presence,
hover and local focus ephemeral with bounded expiry. Erase disposable cache
keys at logout. Historical security evidence follows its own retention policy.
[Scoped instances](../specs/scoped-cell-instances.md), [serving scopes](../specs/server-side-execution/scopes.md).

At admission resolve declared policy floors and writer ceilings, per-value
derived labels, reference acquisition labels, and distinct shape/iteration
entries. Apply the CFC update rule for each component. Declared store policy
ratchets, except for the spec's separately authorized widening transitions.
A verified overwrite replaces the derived component and clears removed
subtree components as prescribed. For a per-member representation of an
array edit, carry the paired member's data labels with the member, retain
existence entries at their logical paths, and apply the attempted-write join
where the spec requires it. Preserve reference identity separately. Dropping and recreating a physical row, rolling a branch
or changing a field name cannot reset a logical field's floor. Preserve the
required tombstones and schema identity across each operation. Verify policy
artifacts on load. Protect the metadata and its observation outcome. An
uninterpretable envelope blocks admission. [Stored envelope](../specs/cfc-stored-envelope.md),
CFC §8.12.8, `08-12-store-label-monotonicity.md`.

Execute commands against a versioned cut. The sequencer validates point,
absence, range and shape observations, target versions, current authority and
CFC evidence before making a command visible. In one database transaction it
appends the outcome and updates rows, constraints, receipts and indexes. A
transaction sees earlier writes in that same transaction. Conflict retries keep
the input event ID, authored ordering and creation identities stable and
re-evaluate against a fresh cut. The server deduplicates by principal, command
ID and payload digest. Reuse with different bytes is refused. A new key for
one voter can commit past a disjoint vote. Two writers toggling the same vote
must serialize. A capacity check such as “at most six orders on this route”
validates the range including inserts, or locks the corresponding quota row.
For Topics, take the counter row and unique index at admission and commit
number, child and membership atomically. A gapless allocator is a real point
of serialization. Allocating blocks is valid only for a contract allowing gaps.
Use the versioned operation codec for concurrent text edits and preserve its
integrated order, anchors and per-range provenance.

Each single-space commit has one authority. Cross-space reads return an
authenticated vector of pinned source revisions with causal dependencies.
Advance an ordinary view when its new cut covers those dependencies. An
invitation or a catalog update can span spaces as separate idempotent commands
with a visible pending state. When admission *requires* simultaneous validity
(e.g., an authorization in one space and a release in another), a
read-then-commit handshake has a race. A fenced prepare/commit protocol
acquires versioned guards on the relevant grant, policy, data and consumption
keys at each authority, in a stable order. A designated durable coordinator
records the decision after all participants prepare. A conflicting revocation
orders before the decision and aborts it, or orders after it. Recover prepared
participants from the durable decision. A partition can block this command.
For Phase 0 restrict such a command to one authority and refuse unsupported
cross-space atomic operations. Ordinary multireader display needs no distributed
write transaction.

Large immutable bytes live in encrypted chunks. Stage, hash and sync chunks
before publishing a manifest within a committed transaction. Orphan staging
chunks can be collected after recovery. A logical blob write appends its own
verified label binding even for identical bytes. Causal dereference still
checks the cell. A direct blob read through its capability requires the
expected canonical label, a matching binding and current readability.
Normalize absent, mismatched and unreadable responses including timing. Hide
physical deduplication from size, billing and upload acknowledgments across
trust domains. Pin chunks needed for retained versions and proofs. CFC §17.4–5,
`17-addressing-and-storage.md`.

Replicate authorized projections with stable row keys and add/change/remove
deltas. Batch by view and cut. Cache the authorized snapshot with its schema,
policy epoch, scope, capability and opaque resume cursor. A reconnect must
reauthenticate and recheck grants, then resume from a covered cursor or receive
a fresh bounded snapshot. Invalidate caches on expiry, policy/label-only
changes or scope changes, including offline client overlays. Offline access
requires an explicit time-limited release to that device. Revocation stops
future delivery and effects. It cannot recall bytes a recipient already saw.
A missing page or disconnected authority is unknown, never proof of absence.

Acknowledge a durable commit after its history and current state have reached
the configured durability boundary (synchronous WAL commit, or quorum commit
if replicas promise failover). On restart replay only decided transactions,
verify the latest witnessed head, rebuild lagging indexes, recover prepared
transactions and resume workflow cursors/outbox attempts. Fence a replaced
writer by epoch. If the only surviving database is older than a witnessed
head, block live authority until the missing suffix or an authoritative
recovery decision is obtained. Backups alone cannot prove which intents are
still unspent.

## What to keep and when to run it

Classify every value by the consequence of losing it. The compiler exposes the
classification and the reason in its plan. Only the first two rows below enter
the semantic history.

| Class | Decision and example |
| --- | --- |
| Authoritative input or decision | Persist inputs that cannot be regenerated identically, authored state and accepted commands, policy/ACL changes, ingress, external responses used in decisions, workflow progress, attempt/consumption records, and evidence required by a trusted boundary. Record external inputs before a dependent commit. |
| Explicit durable output | Persist when the interface promises a historical value independent of future inputs, another owner accepts a copy, a verb commits an immutable result, or a verifier needs a retrievable approved snapshot. Commit the labeled value or an immutable reference plus all inputs/code needed to recover it under retention. A Lunch Poll visit keeps the votes as cast. |
| Replaceable materialization | A multiply demanded, expensive, deterministic group or index may keep an in-memory or on-disk checkpoint. Store its plan, input cut, dependency/trigger witnesses, scope, policy/trust generation, labels and checksum. Validate all before reuse. Eviction changes only performance. A durable handle to a live query can name its definition without freezing its latest value. |
| Transient value | Fuse single-use projections and scalar kernels. Keep a bounded memo or batch buffer during active demand and drop it at release. Recompute infrequent reads. Expose neither cache hits nor insertion order to authored code. |

For example, consider a year's orders, delivery changes and private notes
flowing through normalization, a join, grouping by route, an ordered list and
fifty screen rows. Keep the three source histories and the authorized rules.
Fuse normalization and projection. Build the join arrangements for active
keys. Retain a per-route sum and its contributor evidence while it is reused.
Seek the requested window. Create fifty rows and their patch stream on demand.
Printing a dated manifest becomes an explicit snapshot and, if sent, an egress
record. No other step acquires durability by being expensive. Promote a cache
when measured avoided recomputation over its reuse window exceeds maintenance,
validation, I/O and memory costs under its quota. When demand falls to zero,
evict by weight and age. After eviction, recomputation must produce the same
labeled answer at the recorded cut.

A view subscription is a renewable lease on a projection, identity and budget.
A one-shot read holds a lease until it obtains a result at its requested cut.
Walk demand backward through the compiled plan, acquire keyed input ranges and
reference-count identical authorized subscriptions. Share an operator only
when its scope, capability set, trust/policy context, observation contract and
source cut permit the same labeled output. Byte-identical text is insufficient.
A change uses a reverse index from touched keys/ranges to active operators.
Propagate value **and label** deltas forward to a fixed point, publish at one
cut, then release superseded dynamic subscriptions. Bound state for joins and
sorts. If the full group must be read, charge it as such. On last lease release
drop the graph after a short bounded grace period. Unobserved inputs need only
advance durable versions. A later pull rebuilds from the correct cut.

A cross-space reader acquires upstream demand through an authorized port. Bind
the subscription and return cursor to its viewer and expiry. Missed or repeated
wakes coalesce to a pull from the last covered frontier. Renew or revoke both
ends. The existence of a subscription or an outbound wake can itself disclose
a secret. Keep it inside a trusted partition or require a release to that
endpoint. Otherwise use an already authorized fixed-cadence pull or refuse the
subscription. Demand can select scheduling, never confer authority.

An owner requests autonomous work by installing a durable rule with
a source range, trigger policy, authority, budget, cancellation key and expiry.
A committed input or trusted coarse schedule enqueues its cursor. Process from
the last acknowledged position and atomically record progress with the resulting
command or outbox reservation. Preserve distinct responsibility for each event
where the contract requires every occurrence. Use latest-state coalescing only
where declared. With no viewers, an installed delivery rule continues, a webhook
inbox records ingress, and an ordinary card sleeps. A secret trigger's presence,
absence, cancellation or coalesced membership contributes to the attempt and
to every downstream effect. Re-read current labels for the entire trigger set
at execution, retain the protected causal evidence, and revalidate at admission.
Keep the trigger in the read journal even when a cache supplies the value.
A cache hit replays the verified logical read evidence or falls back to a
fresh evaluation.
Secret work must never create an observable public queue item, diagnostic,
progress pulse, traffic pattern or notification merely by being scheduled.

## Rendering and approving an action

Compile ordinary UI to immutable templates with typed text, style, attribute,
event and keyed-list slots. The browser instantiates a template once, requests
the projected fields for its visible window and applies patches in a batch.
A binding carries the source, scope and observation evidence needed at its
sink. A label-only change can blank a field or withdraw a certification even if
the text is identical. Local scroll position, animation and draft feedback can
update before a server round trip. Discard obsolete patches by generation.
Share template code across users and cache authorized first-page projections
under the materialization rules. Precompute a popular cold page only while its
saved work justifies the cost. Validate the cut and current ceiling before the
first pixel. HTML, VDOM and per-viewer patch streams ordinarily have no
semantic history. Trusted review is the important exception.

Sending a delivery manifest to a named recipient illustrates the path from
review to commit.

1. The invoking pattern supplies a proposed verb, recipient and manifest via
   typed ports. The server resolves their actual capabilities and labels. A
   reviewed template declares the semantic action, all argument bindings, its
   display ceiling and the integrity required of each visible sink. Render an
   isolated confirmation surface with the meaningful recipient, action and
   content bound to those same arguments. Display names alone cannot bind a
   destination. Include origin and stable disambiguating information in the
   trusted presentation.
2. A client-local draft reaches the server as a labeled, scoped input through
   an explicit review submission. Its bytes and normalized interpretation,
   including units, are pinned in a private immutable revision. Typing it does
   not establish its truth or permission to use it for routing. For multiple
   spaces, collect a causally consistent vector of signed source cuts. Fetch
   the required projections and proofs under current authority. If a necessary
   source or draft cannot be disclosed to the verifier, use a verifier trusted
   by that source or withhold certification. A new draft needs a new review.
3. Materialize a canonical labeled review tree in a protected review space at
   a specific revision. Its `RenderRef` resolves the tree for the CFC verifier.
   Bind the digest to the template and component hashes, text and attribute
   sources, nested integrity predicates, locale/format rules, target path,
   bound argument digest, source vector, actor/session and a fresh challenge
   with expiry. Keep the proof closure and tree retrievable for the lifetime
   of any evidence that depends on them. Reconstructing the tree from the
   pinned inputs independently establishes reachability. Hash agreement checks
   what bytes survived. A submitted client tree plus its own hash proves
   neither. Verify every visible text source in a certified subtree, including
   component props and disclosures. Missing evidence withdraws certification.
4. Trusted host chrome owns the review surface, focus, hit testing and gesture
   capture. It isolates untrusted DOM, CSS, overlays, slots, popups and guest
   messages. Bind the gesture to the displayed digest, target, challenge,
   actor, and session in an authenticated event. A guest can request review.
   It cannot issue the trusted event. A server can verify the permitted tree,
   argument bindings and event evidence. Actual pixels, focus and a physical
   gesture still depend on the trusted client presentation and input path. A
   compromised client can lie about those. If policy needs attested input,
   require a measured renderer and supported secure display/input path, or a
   separate trusted confirmation device. Otherwise expose the lower assurance
   level to policy and refuse actions that require the stronger one.
5. At commit, retrieve the tree, recompute the digest, run the gesture/intent
   recognizer and compare the exact verb, recipient, payload, and critical
   versions with the request. Recheck revocations, policy, source labels,
   actor trust closure, input integrity, expiry and single-use state. If a
   reviewed binding or required predicate changed, obtain a new review. Use
   the cross-space fence for live dependencies that must be valid at the
   decision. An unrelated edit outside the reviewed dependency set need not
   invalidate a gesture. A replay returns only the authorized recorded result.

The gesture certifies a particular action on a particular rendering. Its
integrity does not transfer to arbitrary neighboring text or model proposals.
See CFC §3.8.1, `03-core-concepts.md`, §6.2, `06-events-and-intents.md`, and
§18.4, `18-runtime-implementation-profiles.md`, and the [render boundary
composition rules](../specs/cfc-render-boundary-composition.md).

A `cf-iframe` guest may keep arbitrary JavaScript, canvas, audio and local
animation in a separate origin/process. The host supplies reviewed assets,
restricts network/navigation/device/storage capabilities and applies CFC to
**every admission to the guest**. Treat all data supplied to a guest, including
its control and existence, as potentially influencing every guest-originated
write for that lifetime. Constrain writes to declared ports and that accumulated
label, shape delivery at the host, and retire the guest before changing its
clearance. Stronger timing profiles must isolate the entire fine-clock realm,
including other principals using the same hardware, or provide only approved
low-side projections to it. A secret must not reach a general browser realm
on the strength of a promise to mediate its next message. Use host-rendered
components for stronger display contracts. This preserves the guest's
bespoke UI where its inputs are admitted to that presentation sink. For a timing-protected
core, the bridge admits human input through the host shaper and samples
passive guest data only on public windows. It exposes neither a synchronous
guest call nor a round-trip acknowledgment to the pattern. A playback position
is untrusted media content. A profile requiring freedom from externally
supplied fine timestamps must use a host-defined quantized position and a
closed input schema, or decline that guest bridge.

## Verification, recovery and external effects

Build a per-space Merkle append log over canonical semantic commits. A leaf
commits to its previous head, space and branch, code/VM/schema/policy versions,
command origin, authorization at that position, source-cut commitments, writes
with labels, boundary decisions and referenced evidence. Record pinned
external receipts or content with their provenance for nondeterministic inputs.
Verification replays the deterministic interpreter from genesis or a verified
checkpoint and checks each transition, including authority in its pre-state.
An authorized auditor can open the corresponding confidential witnesses.
Someone given only a commitment can verify inclusion and consistency. Release
proofs, sizes and sequence numbers through CFC-aware projections. A raw root
or sequence change can reveal private activity. Use hiding commitments with
protected salts and publish padded checkpoints at an authorized cadence when
that matters. Independent witnesses retain signed roots and compare consistency
proofs to detect forks or a restored server presenting a stale log. Document
the availability and quorum assumed by a client relying on freshness.

Separate log retention from permission to retain secret bytes. Encrypt input
and proof blocks for their authorized retention period, enforce expiry on
dependent materializations, and retain the signed decisions and hiding
commitments allowed by policy. If policy requires destroying the last opening
or decryption key, future verifiers can still check the chain and previously
issued attestations. They can no longer reexecute that input. Declare that
verification level when accepting the event.
[Verifiable execution](../specs/verifiable-execution/README.md).

The ordering host can withhold service. An authorized verifier can detect a
bad transition. Preventing disclosure before verification requires an enforcing
trusted executor. In the attested profile, bind a fresh verifier challenge to
the executor's session key, measured loader, interpreter, CFC kernel, broker,
configuration and approved build provenance. Check the measurement and a fresh
witnessed log root before provisioning decryption keys. Sign a batch root,
then derive individual receipts by inclusion. Rotate keys and measurement
allowlists on upgrade, retaining the historical verification chain. Hardware
attestation says which boundary ran. It cannot establish the truth of an
external response, human comprehension, durable log availability or a browser
gesture by itself. Phase 0 requires reproducible replay and leaves remote key
provisioning and hardware validation to a later gate.

For an external effect keep an append-only attempt ledger at the intent's
single owning authority, shared by all workers and branches. Reserve the next
permitted attempt before dispatch. Bind it to the exact audience, endpoint,
payload, authorization, expiry and a stable provider idempotency key. At the egress fence recheck
live authority, payload digest, exact destination/audience, intent linkage
and every single-use grant bound by the release decision. Record an ambiguous
dispatch as such if the provider never replies. Under CFC §6.5.2, `06-events-and-intents.md`, the
policy-defined commit condition decides consumption. For a local write, claim
and write in one transaction. For a remote effect, an outbox reservation and a
network send are distinct events. On a committed outcome, atomically claim
consumption and record the receipt. On a known non-commit, keep the attempt
and retry only within the authorized budget and expiry. For a send authorized
by a release transaction, keep artifacts that transaction spent even if the
flush subsequently refuses. Only successful post-commit dispatch creates the
permanent sent record, keyed by the idempotency key and binding value digest,
destination, audience evidence, context, time and intent (§8.10.7,
`08-10-validation-at-boundaries.md`). On an ambiguous
outcome, recover by provider reconciliation or idempotent retry if still
authorized. Otherwise freeze the attempt for reconciliation. An arbitrary
remote system cannot promise exactly-once effects. Revocation fences new sends
and cannot withdraw bytes already in flight. Recovery may record their outcome
after revocation without initiating another send.

| Operation | Behavior and invariant |
| --- | --- |
| Transaction abort | Discard uncommitted rows, materializations, ordinary writes and fresh allocations. Publish no view deltas. Keep protected records for attempts that reached a policy-defined boundary. A retry of the same event has the same logical identity. |
| Optimistic rollback | Keep the client's predicted edits in an overlay keyed by command and base cut. On refusal or a different canonical result, remove that edit, rebase subsequent pending edits against authorized state, rerender affected slots and report unresolved edits to their author. Speculation can never authorize egress, consume an intent or certify a review. |
| Multiplayer undo and redo | Append a fresh authorized compensating command naming the original commit. An insert can retract its own statement. An edit can restore a previous value if its expected version still holds. If another editor changed the field, surface the conflict or use the field codec's selective inverse. Revalidate restored bytes and provenance under current policy. Redo is another fresh command. A sent message may be corrected by a new authorized message. |
| Rehearsal branch | Anchor a private copy-on-write overlay at a verified cut. A branch handle is audience- and branch-bound. Read historical data through today's security floor. Give it simulated ingress/egress and branch-only test credentials and receipts. Disable production delivery, durable production jobs and creation of transferable production authority. Record fork and merge boundaries. |
| Merge | Diff the common ancestor, branch and live head by logical key or operation. Repropose selected changes as commands with provenance and versions on the live head. Disjoint edits may compose. Recheck ranges, same-key conflicts, unique claims, current policies and grants. Remap new branch-local entities through a checked map. Branch-only effects, endorsements and receipts cannot cross as proof of a production action. |
| Space recovery | Verify the backup and suffix in isolation. A host-authenticated space owner explicitly chooses a point in this store's own history. Stage the restored rows under a fenced generation, then publish the generation, requesting principal and restored point in one atomic commit. A failure leaves the old generation current. Invalidate old cursors. |

CFC §8.12.10 in `08-12-store-label-monotonicity.md` governs space recovery.
“A restore MUST NOT set, change or delete a standing record.” Keep ACLs, grants, consumed intents, processed
events, attempt cells, release/restore receipts and the external outbox and
egress ledger at their live versions. For ordinary data take the exact recorded
value, existence, iteration, wildcard, derived and reference-label entries.
Remove paths absent at the restored point. At each restored path keep the
least declared policy covering both recorded and current requirements,
including writer and integrity floors, or refuse the whole restore. The
original writer's evidence stays attached to its bytes. The restore itself
mints no new authorship claim and does not rerun historical writer fit.
An edited clone enters through ordinary merge/write admission. Reads of
restored data still use the policy and trust in force when they occur.

Apply the current authority overlay to every historical read, including while
previewing an inverse. The log retains what was true at a position. Reading
that fact now and performing that action again are separate admissions. A
rehearsal of a historical decision can consult the old policy inside an
isolated verifier without regaining its powers.

## Live upgrades and coexistence

Version the wire envelope, field and variant IDs, verb ABI, factory interfaces,
query definition, compiler IR, VM semantics, codecs, CFC profile and manifests
independently. Give an installed piece an explicit active version. Make minor
schema changes additive, with labeled defaults and unknown-field preservation
on updates by old callers. Never reuse retired field or verb IDs. Verify input
contravariance, output covariance, scope, effects and policy obligations on
upgrade. A new required argument, a looser confidentiality contract or a
change to a handler identity relied on by writer policy needs a new interface
or an authorized transition. Pin existing callers to the older verb until
there is a verified adapter or the caller upgrades. A version alias cannot
transfer a previous implementation's integrity endorsement.

For an incompatible field change, allocate a new field or entity version and
run a deterministic migration command with explicit source and destination
capabilities. Each batch records its cursor, source versions, target versions,
code digest and output labels. Read source fields with their observation,
control, shape, authority and integrity evidence. Write through ordinary CFC
admission. Uninterpretable metadata blocks that record. A broader destination
requires an independent authorized release. A default cannot manufacture
integrity for missing historical evidence. Keep the previous representation
available to pinned readers. While copying, tail the canonical log and
conditionally apply deltas, or briefly fence writers during cutover. Switch
routing and the caught-up frontier atomically. Handle old-client writes via a
checked adapter or refuse the obsolete command with a specific upgrade path.
Never let two format writers own a field concurrently. Rolling back a code
pointer is safe only where that implementation can interpret live state and
policy. Otherwise append a forward repair. Old receipts continue to resolve
their exact interpreter, policy and data versions.

Bring up the new evaluator as a read-only consumer of a writable rehearsal
copy of v2. A bridge translates a legacy address to a handle only under a
real grant from the source authority. Retain mappings for cell aliases, cause
IDs, member keys and scope. Map legacy writable fields, event streams, op
cursors and persisted outputs case by case. A legacy caller with a handle to a
historical derived value must still be able to read what that interface
promised. Preserve such outputs at the adapter while moving internal
intermediates to query plans. Opaque dynamic JavaScript can remain in the
existing enforced engine behind a labeled, versioned interface. It gets no
ambient access to new storage. An unsupported guest or policy dependency keeps
its piece on that path.

At takeover record the v2 snapshot and log frontier, signed authority mapping,
code/policy pins and reconciled outstanding jobs, consumptions and external
attempts. Classify unverifiable legacy history explicitly as imported under a
named trust assumption. Preserve the original bytes and provenance. The new
log proves continuity from the import commitment. It cannot supply a missing
historical proof. At first, assign one writer per whole space and fence old
clients at the existing protocol gateway. Switch back only after proving the
legacy reader represents every accepted new-format value and security change.
Keep cross-engine calls versioned, capability-checked and idempotent throughout.
[Source lifecycle](../specs/piece-source-lifecycle.md), [contract and populated
state tests](../specs/pattern-update-testing.md), [space clone rehearsal](../development/space-clone-rehearsal.md).

## Implementation and decision gates

- [ ] **Phase 0 — one vote, one observer contract.** Use the existing Lunch
  Poll fixture and a populated three-voter, four-option space. Limit the
  candidate to the cast/recast operation, keyed vote list, tally and rendered
  card slots. Freeze the event stream, profile identities, initial state,
  policy and authorized view contracts. Keep the existing client harness and
  wire-visible results. Build a small independent interpreter for only the
  required operators and a shadow current-row index behind the existing
  sequencer. Skip a general language frontend, new consensus protocol and TEE
  in this experiment. Lower the actual handler's profile-presence read, roster
  membership check and five-minute clock input before the keyed vote edit.
  Same color today removes the vote, the same color on a prior day recasts
  it, and a missing tick yields no vote. For a color change emit minus one
  old row and plus one new row to the option/day group. Track contributor
  label multiplicities as well as the count, so removing the last contributor
  with a clause updates the aggregate's label. A keyed roster lookup can
  replace the observable roster scan only if its observation contract is
  equivalent. Count any unsupported observation as an incomplete slice.
- [ ] **Semantic oracle.** Feed both engines the same commands, concurrent
  submissions, committed order, source cuts and shaped ingress. Compare
  accepted and refused attempts, values, canonical per-observation labels,
  control/trigger evidence, grants consumed, projected rows and authoritative
  effects. Compare histories at logical boundaries after mapping legacy cell
  identities. Check reads and labels after restarting with all caches empty.
  Reorder independent events, switch viewers and sessions, edit one private
  vote, revoke a grant between render and cast, attempt a duplicate, and
  disconnect/reconnect mid-burst. Compare an unauthorized viewer's entire
  released trace, including missing results, ranks, packets and wakes, across
  low-equivalent runs. Check two independent issuers and a private annotation
  as small relation fixtures. For normative decisions use the pinned spec
  functions and Lean examples where available. Use specs `main` at
  `603cc13a` for the restore and per-member array rules (§8.12.10 and
  §8.10.2.3). The supplied local specs checkout is `9c9e96d0`. The labs
  [correspondence snapshot](../../runtime/runner/src/cfc/kernel/spec-snapshot.json)
  pins `239fc839`. Record the chosen function versions in the oracle. A known
  discrepancy with the current runtime needs a spec-grounded verdict. No
  unexplained decision difference passes, including an over-restriction that
  breaks legitimate composition.
- [ ] **Cost experiment.** Test the same external workload in the two engines
  with the same authorization, durability, hardware, input sizes and viewer
  demand. Compare full server execution, identical rendered projection and
  cold/warm states. Alternate arms for at least five independent paired runs
  after warm-up. Record median, p95 with sample count, range and paired ratios.
  Collect enough bursts to estimate tails before applying a tail gate. Measure
  dispatch to local echo, durable watermark coverage, all-replica visibility,
  and a separate browser run to painted tally. Capture CPU samples by process,
  post-GC heap and peak RSS, log/index bytes per command, indexed rows visited,
  frames/bytes per viewer and memory after lease expiry. Include direct v2
  writes with the same validation as a storage control. Measure an unfused
  candidate with the same storage and a fused candidate on the v2 adapter to
  distinguish execution savings from storage savings.
- [ ] **Decision.** Require equal oracle outcomes, zero committed UI/intermediate
  rows for the candidate and one vote-row change per recast. At fixed visible
  window and three viewers, scale the board behind it by 10× and require
  incremental visits bounded by changed keys, affected groups and delivered
  rows, allowing index seeks. At fixed data, vary viewers from zero to one to
  three, then ten. Check that undemanded tallies perform zero evaluation after
  lease expiry and a durable rule still processes each input once logically.
  Proceed with the larger investment if the candidate halves median
  durable-settle latency and peak process RSS on the three-voter case, with
  equivalent CFC decisions and no repeatable regression in p95 painted latency. These are targets. If the existing write
  barrier or fan-out dominates both arms, keep the smaller proven change and
  rerun the experiment before investing in a compiler or storage migration.
- [ ] **Phase 1 — broaden the compiler.** Add a source frontend and machine-checked
  admission for the supported subset. Port Topics as the second
  pattern, including concurrent number allocation and temporary absence of a
  projection. Add join/retraction, private annotation, trusted review,
  workflow cancellation and an offline guest fixture. Differentially test
  every optimization, including with label-only changes. Replay under two
  interpreter builds. Publish the CFC correspondence and deployment profile.
  Time first useful board render and measure surviving heap for repeated
  page changes under a bounded demand window.
- [ ] **Phase 2 — live coexistence.** Rehearse a populated social space, then
  FabriChat offers across two authorities and a recorded Deep Research tool
  loop. Exercise revocation at prepare/dispatch, guest isolation, a crash
  during external dispatch, key rotation, historical replay and cutover with
  old callers. Verify immutable inputs, post-upgrade state, label/provenance,
  delegated verbs and visible UI against the existing compatibility suites.
  Enable production writes for an opt-in space only when recovery, fencing
  and the rollback/forward-repair drill pass.
- [ ] **Phase 3 — independently verifiable hosting.** Verify inclusion and
  consistency from a second implementation, simulate checkpoint equivocation
  and loss of the latest local database, then measure witnessed checkpoint and
  attestation amortization. Provision real keys only for a tested measurement
  and freshness profile. Publish what a remote verifier and a human approving
  an action each still have to trust.
