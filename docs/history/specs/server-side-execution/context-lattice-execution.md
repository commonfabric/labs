---
status: historical
created: 2026-07-15
archived: 2026-08-02
superseded-by: docs/history/specs/server-side-execution/v2/README.md
reason: "Learning-run artifact of the first server-primary implementation (context-lattice claims design); the arc was concluded 2026-08-02 in favor of a rebuild from an updated spec."
---

# Context-Lattice Execution: Scoped and Cross-Space Server Authority

Status: reviewed design; the lattice mechanism is landed through C2 —
C0 (dynamic-read admission), C1 (user lanes, 2026-07-17), and C2
(session lanes, complete 2026-07-18) are implemented on the Phase 0–2
branch per the implementation plan's Phase 4 status paragraphs, with
staged enablement (§6) dial-off in production. C3/C4 (cross-space)
remain design; the §8 register and §9 carry the dated per-item truth. This is the reviewed design that
[README.md](./README.md) Phase 4 names as its entry requirement, extended to
cover session context and cross-space execution (gaps G9 and G16), because
the review of Phase 2.5 concluded that a permanent client-computed carve-out
is the wrong end state.

Author: design session 2026-07-15, from the Phase 2.5 measurement evidence
(see the
[interactive-latency investigation](../../../development/performance/server-execution-interactive-latency-2026-07-15.md)
and implementation-plan §4.5).

Related: `docs/specs/server-side-execution/README.md` (§3.2.1 context keys,
§5.B.6 scoped boundary, §6.8 cross-space, G9/G16/G17),
`docs/specs/scoped-cell-instances.md`, `docs/specs/cfc-*` (scope and label
semantics), `docs/specs/memory-v2/` (scope_key partitioning).

---

## 1. Why full context support, not a carve-out

Phase 2 claims only provably same-space, space-scoped actions. Measurement
on real patterns showed what that boundary costs:

- **Coverage collapses on real graphs.** Product derivations routinely read
  entity documents through links (lunch-poll tallies, list projections).
  Any read the transformer cannot enumerate made the action unservable
  (`dynamic-read-outside-static-surface`) and its durable rows
  session-qualified, so the flagship multi-client fixture ran an entire
  vote workload with zero server recomputes: 434 of 438 accepted-commit
  notices matched no demanded stale reader.
- **The fail-closed direction is prove-a-negative.** To classify an action
  broadly, the host must prove its whole surface never touches narrower
  scope — and incomplete, dynamic, or unknown surfaces therefore start at
  `session` and never promote (§3.2.1). Uncertainty anywhere poisons the
  claim. This is the same "follow every link to prove absence" burden the
  original design pushed off the client; it landed on the classifier.
- **Every carve-out keeps the reconciliation machinery alive.** Overlays,
  settlements, revocation handling, and unservable churn exist because the
  server cannot own everything. Each increment of coverage shrinks the
  surface where that complexity operates; a permanent PerSession or
  cross-space carve-out fixes it as a floor.
- **Trust.** The eventual goal that server-verified computation can anchor
  downstream integrity applies to session-derived state too. Since
  session-ness propagates through link chains, a permanently unverified
  region taints everything downstream of it.
- **Session context is the majority, not the edge case.** After C0 landed,
  the lunch-poll space's durable rows classify as 24 space / 13 user /
  **226 session** context — and only 7 of the 226 read exclusively
  space-scoped documents; the rest genuinely read PerSession state (drafts,
  selections, per-viewer clocks) that saturates real UI graphs, including
  the vote-tally chains. The lunch-poll placement gate therefore cannot
  pass before C2: its workload's readers live in session context, so
  space-lane wake lookups correctly match nothing. Any design that treats
  session lanes as deferred hardening defers most of a real graph.

The design goal, then: **one execution mechanism, parameterized by context
rank, in which the conservative default flips from fail-closed-unservable
to fail-open-to-narrowest-lane.** An action whose context is uncertain is
not rejected; it is served in the narrowest admissible lane. Within one
implementation fingerprint, classification only narrows — §3.2.1's
"observed absence alone can never promote" rule is unchanged; the
broadening path is a new fingerprint whose trusted summary certifies a
broader surface (Open question 2). What disappears is the prove-a-negative
*admission* burden: uncertainty selects a narrower lane instead of
unservability.

PerSession inclusion is deliberate (revisiting §5.B.6's deferral):
session-scoped derivation does not need Phase 5 events. Its inputs arrive
as ordinary accepted commits — the session's own scoped writes and any
other principal's shared-state writes alike — and execution authority
comes from the lane's own grant (§3), independent of which commit caused a
recompute. (The causal-origin pattern the builtin broker uses for
`causalActorMatchesSponsor` is *only* an egress-consent precedent; an
earlier draft generalized it into lane authority and review showed that
unserves every cross-session-caused recompute.) Events remain the Phase 5
vehicle for *handlers*; derivations ride the lattice.

## 2. The lattice, restated as an execution model

`SchedulerExecutionContextKey` already forms the lattice
`space < user:<principal> < session:<principal>:<sessionId>` for durable
metadata (§3.2.1, implemented). This design makes it the execution
primitive:

- **A lane is (branch, space, contextKey).** Phase 2's one-Worker-per-
  branch/space becomes one Worker hosting multiple context lanes. The
  `space` lane is exactly today's behavior. Lanes share the Worker's module
  cache, replica, and provider channel; they do not share scheduler state,
  claims, or acting context.
- **Claims and settlements carry the lane's contextKey.** The
  `ExecutionClaim.contextKey` field exists and is pinned to `"space"` in
  Phase 2; the protocol shape does not change. **The W2.1 routing contract
  does change:** exact-contextKey matching is not reproducible client-side,
  because the server's lane choice folds in durable context floors the
  client cannot see (including a global floor narrowed by *another*
  principal's runtime evidence). A client that derives `space` while the
  server claims at `user:<did>` would silently never suppress — restoring
  the write race for exactly the actions this design adds. Routing is
  therefore **chain-scoped**: match the `ActionClaimKey` minus contextKey,
  then accept iff `claim.contextKey ∈ {"space", user:<my did>,
  session:<my did>:<my sessionId>}` — the client's own lattice chain. A
  claim naming another principal or another session never matches; a claim
  broader or narrower-within-my-lattice
  than my local estimate still suppresses, which also gives continuity
  across lane moves. There is deliberately **no rank comparison against the
  client's own estimate**: the server's floor may lag the client's local
  evidence (or vice versa), and rejecting a broader-than-my-estimate claim
  would leave client and lane both executing into *different* scoped
  instances — a divergent-duplicate window. Accepting it instead parks the
  client on a lane that, when it performs the narrower read, firewall-
  rejects, narrows, and reissues under revoke-before-issue — the same
  fail-open correction path as every other misclassification.
- **Control events are context-scoped, not space-broadcast.**
  Session-context claims/revokes/settlements are delivered only to the
  session their contextKey names; user-context events only to that
  principal's sessions; space-context events to all capable sessions (as
  today). Without this, session lanes make the control feed and reconnect
  snapshots O(sessions² × actions) — every session storing and replaying
  every other session's per-invalidation settlements — and the bounded
  suffix would thrash into full snapshots. Scoping also shrinks a
  reconnect snapshot to "my lanes + the space lane," which is what keeps
  the reconnect story coherent at scale.
- **Live claims for one action must be routing-disjoint.** Claims keyed by
  full `ActionClaimKey` would otherwise permit a space-lane claim and a
  session-lane claim for the same action to be live simultaneously with
  one client matching both. The invariant, checkable at issuance: for one
  (branch, space, pieceId, actionId, fingerprints) tuple, no single client
  identity (did, sessionId) may match two live claims under the
  chain-scoped acceptance rule. That permits the legitimate fan-out —
  `session:alice:s1` and `session:bob:s2` coexisting, since no client
  matches both — and forbids space+anything and `user:p` +
  `session:p:sN`. A lane move is ordered **revoke-before-issue** on the
  control feed — the interim window is explicitly client-authoritative
  (fail-open, as everywhere else), and each issuance in a narrowing
  fan-out follows its own revoke-first ordering.
- **Demand stays doc/piece-shaped and connection-owned.** A session's
  demand implies demand for its own session-context lane; user-context
  lanes aggregate demand from all of a principal's sessions. No new demand
  message is required; the host derives lane demand from the session that
  published it.
- **Classification becomes lane *selection*, not admission.** The router
  and the engine derive the action's effective context from observed
  surfaces exactly as §3.2.1 does today, with one inversion: an action that
  lands narrower than its current lane is not unserved — its claim moves to
  the narrower lane (next run executes there), and only genuinely
  inadmissible surfaces (cross-space writes before C3, foreign-space
  anything, unknown action kinds) unserve.

### 2.1 C0 — dynamic-read admission (implemented)

The first inversion step, already landed, applies within the space lane:

- Reads discovered outside the static read envelopes no longer unserve a
  claimed attempt and no longer force the session context floor. Each
  dynamic read must itself be same-space and effectively space-scoped,
  enforced per address by the router
  (`dynamicActionTransactionUnservableReason`) and the engine firewall
  (`assertSpaceScopedAddress`); envelope-covered surfaces keep the certified
  static-summary judgment (so a certified cross-space PerUser summary still
  classifies at `user`).
- Writes remain strictly bounded by their declared envelopes at every
  layer (`schedulerRuntimeWritesExceedSummary`, router write coverage,
  client `observationMinimumContextRank`). Authority follows writes; reads
  determine wake correctness, which follows the per-run actual-read index:
  each accepted attempt's observation indexes the reads that run actually
  performed, and a read set can only change through a document the previous
  run already read — the same soundness argument client reactivity relies
  on.
- Safety: a dynamic read that turns out session- or user-scoped, or
  foreign-space, still rejects the whole transaction at the firewall and
  narrows the context floor — fail-open to the client (Phase 2) or to the
  narrower lane (this design), never a partial apply.
- **Companion invariant: no commit may name a host-unresolvable localSeq.**
  Executor-shadow versions and claimed-overlay versions never receive a
  server resolution; a pending read naming one fails apply forever
  ("pending dependency not resolved"). Both replicas therefore rebase such
  reads onto the confirmed base beneath the local version before send
  (`rebaseUnresolvablePendingReads`) — which is §B.3's contract stated
  operationally: conflict detection compares against committed state.
  C0 made the client half of this reachable for the first time (real list
  computeds staying claimed meant handlers read claimed overlays; without
  the rebase, their source commits could never land).

C0 alone moves most real same-space derivation into claimable territory; it
is also what makes the wake index see link-following readers, dissolving
the discovered chicken-and-egg (unservable actions were never indexed, so
their inputs' commits woke nothing).

## 3. Acting context and authority

The Worker executes a lane's actions **as** that lane's context, not as the
space sponsor. Authority is anchored on the **lane itself**, never derived
per causal wave (an earlier draft bound session lanes to the causal origin
commit's session; review showed that unserves every cross-session-caused
recompute — Bob's vote invalidating Alice's session-context tally — fails
on coalesced waves with mixed origins, and is undefined on cold lane
starts, so it was replaced):

- **Space lane:** unchanged — the user-sponsored `ExecutionLease`
  (`onBehalfOf` one WRITE-capable requester).
- **Session lane:** authority is a host-derived **lane grant** anchored on
  the lane-owning connected session, validated exactly as the sponsor
  binding is today (live session, bound principal, owning connection —
  the `bindExecutionSession` checks). The Worker never holds session
  credentials: session-context commits traverse the provider under a
  host-derived `actingContext` that the engine validates against the
  claim's contextKey and the live lane grant, exactly as
  `executionClaimAssertion` is validated today. Which commit *caused* a
  recompute is irrelevant to lane authority: any principal's accepted
  source commit may invalidate a session-lane action, and the recompute
  runs under the lane's own grant.
- **Scoped-lane builtin egress follows client-equivalent semantics**
  (resolved by spec-owner review, 2026-07-15). A session-context builtin —
  Alice's `generateText` over shared poll data — is Alice's own standing
  side-effect that re-fires in reaction to anyone's data change. That is
  exactly what her client does today: Bob votes, Alice's browser reruns
  the builtin under Alice's identity while her app is open. A session lane
  reproduces those semantics with the same exposure window (the lane
  exists only while her session is connected), so foreign-caused
  recomputes perform egress under the lane grant with no causal-origin
  check. §B.5's causal-actor/sponsor-match rule remains where the
  confused-deputy risk actually lives: the **space lane**, whose executing
  identity is an unrelated volunteer sponsor. The one genuine extension is
  offline user-lane egress under standing delegated keys (firing with no
  session open) — that consent question rides Open question 1.
- **Per-lane fencing.** Each lane grant carries a monotonic **lane
  generation**, host-internal — not a wire-protocol field on claims (§2's
  protocol-shape promise stands; claim incarnations already fence
  settlements). Its check locus is the host provider: **every lane
  operation, scoped point reads included, validates the live lane grant
  and its generation**. That is the generation's unique job — commits are
  already fenced atomically by the lease generation plus exact live-claim
  resolution, but a queued scoped *read* arriving after the owning session
  died has no claim to check, and user-lane re-anchoring needs an
  incarnation name. Lane drain = fence that generation immediately, revoke
  that lane's claims, leave sibling lanes untouched — §B.8's drain
  semantics at lane granularity. The host performs this drain when the
  lane-owning session disconnects, including mid-settle: the host, not the
  Worker, is the revoker of record for a dead session's claims. Exact
  accepted replays remain idempotent, as with lease fencing.
- **User lane (G16):** a user-context lane needs authority that outlives
  any one session. v1 anchors the lane grant on one live authenticated
  session of the principal; when the *anchoring* session disconnects while
  other sessions of the principal survive, the lane takes a bounded drain
  and re-anchors on a surviving session under a new lane generation — never
  a seamless mid-settle handoff (mirroring sponsor-loss semantics). The
  lane fully drains when the principal's last session disconnects (its
  state is durable; nothing is lost). A standing delegated execution key —
  revocable, per (user, space) — is the hardening path that lets a user
  lane run with zero connected sessions (offline continuation); it slots in
  behind the same `actingContext` seam without changing lane mechanics.
  Choosing standing grants vs session-derived anchoring for v1 is Open
  question 1.
- **CFC:** commits in scoped lanes carry the acting context's principal for
  label validation, identical to the same commit arriving from that user's
  client. `onBehalfOf` records execution authority; provenance records the
  acting context; neither is semantic authorship (§B.7 unchanged).

## 4. Lane lifecycle and cost model

- **Session lanes are as ephemeral as their sessions.** Demand for a
  session lane exists only while that session is connected; disconnect
  drains the lane (bounded, per-lane fencing per §3). Durable rows are
  already session-qualified, so a reconnecting session's lane rehydrates
  from its own rows. Parked wake for session lanes is skipped: with no
  connected session there is no reader to serve and no acting context to
  bind — commits accumulate dirty markers and the lane catches up on
  reconnect. This skip is staleness-only — but the argument must be stated
  against what `docs/specs/scoped-cell-instances.md` actually permits, not
  against an invariant it does not have. That spec's contract: a
  computation's *output* takes the narrowest-of-read scope, with broader
  output locations storing **links** to the scoped instance; and,
  separately, narrow-to-wide **value** writes are explicitly sanctioned as
  the data-widening path — handlers and lifts writing into passed-in cells
  do not change the target's scope. Two consequences:

  - **Lane broad writes are identical across lanes by construction**
    (resolved by spec-owner review, 2026-07-15). When a lane computation's
    output lands in a broader instance, what the runtime's output-scoping
    step actually writes is a **self-redirect link naming only the scope**
    — never the user DID or session id; the reading runtime context
    supplies those. Every lane therefore writes the byte-identical link
    value at the identical address. Concurrent lanes racing on it are
    convergent identical writers, not competing ones: the second lane's
    diff elides the unchanged write, and a same-instant race retries into
    a no-op. True narrow-to-wide **value** widening is the handler path —
    and handlers run once per event at their origin, are unservable in v1,
    and move via Phase 5 events later, so they are never lane-recomputed.
    No lift carve-out is needed. Primary enforcement stays in the runner's
    output-scoping step; the execution firewall keeps the link-shape check
    on broader-instance lane writes as the backstop — a lane commit
    carrying a broad *value* write indicates output-scoping failed and is
    rejected.
  - **Wake soundness, restated.** Parked-lane wake skip is sound because
    *lane-authored* writes are so constrained: a lane's commits touch its
    own scoped instances plus scope-naming output links whose values never
    vary per lane. Handler-authored narrow-to-wide value writes land as
    ordinary broad commits from their origin and wake broader lanes
    through the normal accepted-commit index — no scoped-lane wake is
    involved, so skipping it loses nothing.
- **User lanes follow principal liveness** (any connected session of the
  principal) in v1; with delegated keys they may also serve wake-on-commit
  while offline, which is precisely the async-durability win PerUser state
  wants (cross-device continuation).
- **Cost honesty:** session-context state has exactly one reader, so
  server-executing it deduplicates nothing — it is pure added compute,
  bought for uniformity and eventual verification. The bill scales with
  active sessions' derivation activity, concentrated in hot UI chains.
  Two costs the sum understates: **serialization** — the sum of what N
  browsers compute in parallel lands on one isolate per space (Worker
  threads notwithstanding, lanes in one Worker share a thread), and Phase
  2.5 measured a *single* lane lagging 8–22 s before its fixes — and
  **lane cold start** — Runtime construction, piece instantiation, and
  rehydration on every session connect, pure overhead for short-lived
  sessions. C2 therefore carries an explicit acceptance gate: settlement
  latency under at least three concurrent session lanes on one space must
  stay within the agreed budget. Mitigations, all existing mechanisms:
  authored `debounceMs`/`throttleMs` on hot computeds apply in lanes
  exactly as on clients; lanes hibernate with their sessions; the
  SQLite-primary model keeps parked lanes at zero memory; and rollout can
  gate session-lane claims independently (see §6) if the fleet bill
  surprises. Expected shape: server compute approaches the sum of client
  compute — the §2.1 N× redundancy replaced by 1× client speculation + 1×
  server verification per session, which G17 then reduces on the client
  side for remote-caused work.

## 5. Cross-space execution (G9)

Cross-space is the one genuinely different beast — and it is **on the
pre-ship critical path** (owner decision, 2026-07-15): shipping evaluation
before C3 lands is restricted to single-space cases. Multi-host is a
**requirement**, not a deferred gap. The design consequence: the
cross-engine seam below (accepted-commit subscription for foreign wake,
authenticated foreign point reads, authorization-epoch propagation, and
the vector basis) is specified as a **protocol between hosts —
`Server`↔`Server`, with engines passive substrate — not as in-process
calls between engines** (decision #1, ratified at the 2026-07-17 panel and
code-verified: every cross-space touch lives in `Server`, engines never
reach across the space boundary; C3A21). Today's same-process primitives
become its first transport, and the first step beyond co-residency targets
**co-hosted hosts: low-latency, reliable links** (same deployment
locality). That
assumption set is explicit and load-bearing: it permits synchronous-ish
point reads and epoch checks without partition-tolerance machinery;
geo-distributed hosts are a later transport with its own design. C3 built
against the protocol works identically over both of the first two
transports.

- **Reads first.** A claimed action with certified or dynamic foreign-space
  *reads* can be served once settlements carry a **vector input basis**
  (`inputBasisSeq` per space) and the executor's provider can perform
  authenticated point reads against the foreign space under the acting
  context's authority (the same ACL path as that user's client session).
  Two consequences must be named, not discovered: servability of a
  cross-space action under the *space* lane depends on the current
  sponsor's foreign-space access, so sponsor rotation may legitimately flip
  claims for reasons invisible to the action (scoped lanes do not have
  this: their acting principal is fixed); and the home host needs a new
  **foreign-readers index** — foreign address → home-space demanded
  readers — consulted when the foreign engine accepts a commit, because
  today's stale-reader lookup only queries the committing space's own
  engine.
- **Client reconciliation changes are real work, not a footnote.** Overlay
  basis and confirmation tracking are per-space-replica structures; a
  vector basis requires correlating space-B confirmation events into an
  overlay held in space A's replica. The drop rule generalizes per
  component — an overlay drops only when every component of the
  settlement's vector covers the overlay's basis for that space — and this
  introduces a named divergence window, the vector analog of §B.4's
  non-transitive scalar window: a settlement's B-component can cover the
  overlay while the client's own B replica still lags, so the revealed
  home-space confirmed value reflects B-state newer than what the client
  displays from B. Accepted, brief, self-healing, and counted, exactly as
  §B.4 counts its window.
- **The settlement-metadata channel is an explicit owner decision, not a
  silent leak (C3A19 — the one open owner decision of C3, like C2.10's
  provisional latency budget).** A vector settlement carries the foreign
  component's `{space, seq}` to every session the home delivery predicate
  matches, so a session whose principal lacks READ on space B learns B's
  id and a monotonic seq (never B's contents — the point read runs under
  the *acting* principal, and B's document never rides the settlement).
  Two contracts close this, and the owner picks one:
  **(a) declare-and-count** — accept the id+seq exposure as a bounded
  metadata window and surface it beside the divergence counter through a
  `routeDiagnostics` counter (this is what C3.9 **implements** today,
  matching how §B.4 counts rather than hides its window); or
  **(b) strip** — filter foreign components out of settlements delivered
  to sessions whose principal lacks READ on that component's space
  (a delivery-time filter in `#sessionAcceptsClaim`'s settlement arm),
  accepting scalar-only reconciliation for those sessions. The table
  carries this explicitly rather than shipping (a) by default without a
  recorded ruling; flipping to (b) is a localized delivery-arm change, not
  a protocol change.
- **Foreign permission changes are fenced by an authorization epoch, not
  just named.** "Losing access revokes the claim" has a TOCTOU hole
  without a mechanism: the foreign ACL can change after the point read and
  before the home-space result commits. Each cross-space claim (and each
  attempt) binds a **foreign authorization generation** — a per-(space,
  principal) epoch the foreign engine bumps on any ACL mutation affecting
  that principal. An ACL bump revokes claims holding the old generation,
  and the home-space accept transaction revalidates the bound generation
  before applying — a stale generation makes the whole attempt settle
  canonically unserved, like any other firewall rejection. The C3 gate
  covers both shapes: revocation while idle, and revocation between the
  foreign read and the home apply.
- **Writes later — and dual leases are necessary, not sufficient.** A
  cross-space *write* requires the executor to hold both spaces' execution
  authority for the action's transaction (never split; §B.2's whole-action
  rule is unchanged): claim issuance gated on an `ExecutionLease` in every
  written space, fencing in each. But leases solve *ownership* only. The
  current storage contract applies multi-space commits **sequentially with
  no cross-space atomicity**: commits stop at the first per-space failure,
  earlier spaces stay durable, and the cross-space state is explicitly
  indeterminate (`packages/runner/src/storage/interface.ts`, the
  multi-space opt-in contract). Clients live with that today because their
  writes are convergent; an *authoritative* executor cannot — a settlement
  must never claim whole-action success when the second space failed, and
  client overlay reconciliation and fail-open reruns are undefined against
  an indeterminate partial apply. **C4's entry prerequisite is therefore a
  coordinated commit protocol for co-resident engines** (prepare/outcome
  record with recovery replay across both databases, or an explicit
  per-space partial-outcome settlement vocabulary with defined client
  behavior for each partial state) — its own design, reviewed before C4
  starts. Until then, cross-space writers stay client-authoritative — but
  by then they are the *only* residual class.

## 6. Rollout: one mechanism, staged enablement

Build the lattice once; enable claim issuance per context rank behind the
existing `serverPrimaryExecution` flag plus one internal, owner-invisible
dial (not a new user-facing mode): space (today) → user → session →
cross-space-read → cross-space-write. Staging is pure risk management —
fail-open claims mean the client never classifies anything at any stage;
an un-enabled rank simply behaves like Phase 2's unclaimed fallback. The
dial is registered in `EXPERIMENTAL_OPTIONS.md` with a removal path (fully
folded into `serverPrimaryExecution` once all ranks graduate).

Two hard rollout rules the dial alone does not give:

- **Version skew needs a subcapability, and lane opening must be gated on
  it.** Scoped claims require the chain-scoped routing of §2; a Phase-2
  client negotiates today's capabilities, would receive session-context
  claims for its own session, match none of them (its keys say `space`),
  and never suppress — while the server also executes: duplicated compute
  plus write races on the hottest per-keystroke state, strictly worse than
  flag-off. Scoped claim delivery therefore rides a new handshake
  subcapability (`context-lattice-claims-v1`), and — the load-bearing
  half — the host must not open a session lane for a session that did not
  negotiate it. **User lanes need the stronger, principal-wide rule:** a
  user lane may open only when *every* connected session of that principal
  has negotiated the subcapability, and admitting a non-negotiating
  session of the principal **fences the lane's generation and revokes its
  claims before that session's demand/watch barrier completes** — no
  window in which the Phase-2 client and the lane are both authoritative.
  Otherwise a principal running one negotiated and one Phase-2 client
  would have the Phase-2 session committing user-scoped derived writes
  against the lane's commits — the exact write race this gate exists to
  prevent, created by its own half-measure. The C1 gates include a
  mixed-version reconnect fixture: a Phase-2 session of the same principal
  connecting mid-run drains the user lane before it can observe or race
  any lane commit.
- **C2 on multi-session spaces is gated on the Phase 3 feed** (or at
  minimum session-scoped watch filtering). Session lanes add roughly one
  server commit per session-derived change per session — multiplying
  exactly the per-session graph-query re-evaluation that the Phase 2.5
  measurements identified as the dominant flag-on cost. Enabling C2 before
  that cost is structural-fixed would multiply the known bottleneck.
  **Satisfied (2026-07-17):** the feed landed end-to-end — F1–F4, F5's
  retirement mechanism behind the per-space admission dial (FW5), and
  F6's session-scoped cohort filtering (which is exactly this bullet's
  "at minimum" clause) — so the structural fix is in place and the C2
  mechanism (landed 2026-07-18) built on it. What still sequences
  *enablement* is rollout, not this gate: the per-space dial plus the
  live W2.9-style measurement (plan, F5 protocol).

Interactions:

- **Phase 3 feed:** claims-with-closures become the feed's coverage source.
  Lattice lanes multiply claims, which is exactly what the doc-set feed
  needs to retire per-session graph-query re-evaluation — the measured
  dominant flag-on cost (main-isolate traverse stalls). Sequence the feed
  as soon as space+user lanes give closure coverage on the dogfood spaces;
  do not wait for cross-space.
- **Phase 5 events:** handlers still move via signed envelopes later.
  Session lanes make that cheaper — the acting-context machinery and
  session lanes built here are exactly what server-side handler runs need.
- **G17 client suppression:** unchanged contract (claimed → may stay cold
  for remote-caused invalidations); the lattice only widens what is
  claimed.

## 7. What changes where (implementation sketch)

| Surface | Change |
| --- | --- |
| `packages/runner/src/scheduler/servability.ts` | context-rank classification instead of space-only rejection: `non-space-*-scope` reasons become lane-selection outcomes; broader-instance lane writes are validated as scope-naming links (§4); cross-space reads are admitted behind the `cross-space-read` claim-rank stage as of C3 (landed 2026-07-18/23), cross-space writes stay inadmissible until C4 |
| `packages/runner/src/executor/executor-worker.ts` | one Runtime per lane (session/user lanes constructed on demand inside the same Worker), lane-keyed candidate/claim maps; acting context threaded to the provider. **The Worker replica must be re-keyed by effective scope key** — the client replica keys documents by declared scope because a client is single-session; a multi-lane replica holding two sessions' instances of one id collides otherwise. This re-keying (doc map, pending versions, overlays, unresolvable-read rebase, provider sync frames, lane-tagged read resolution) is the intra-Worker confidentiality boundary and is load-bearing, not a refactor detail |
| `packages/runner/src/storage/v2-host-provider.ts` | `actingContext` on commits; host validation against claim contextKey + the live lane grant (per-lane generation); scoped point queries under the acting principal |
| `packages/memory/v2/server.ts` / `engine.ts` | claims/settlements/wake queries keyed by contextKey (schema already carries it); lane grants with per-lane generations and host-side drain on session death; context-scoped control-event delivery (§2); the `context-lattice-claims-v1` subcapability gate on lane opening (§6); session-lane demand derivation; foreign-readers index and vector basis (C3) |
| `packages/runner/src/storage/v2.ts` (client) | **chain-scoped claim routing replaces exact-contextKey matching (§2 — a W2.1 contract change)**; overlay basis becomes per-space vector in C3 with the cross-replica confirmation plumbing §5 names |
| docs | EXPERIMENTAL_OPTIONS entry for the rank dial; runbook signals per lane rank |

Phasing (each phase red-green, one PR-sized WO series like Phase 0–2):

- **C0 — dynamic-read admission (implemented).**
- **C1 — user lanes:** lattice lane infrastructure, acting-context seam,
  user-rank claims, session-anchored user authority. Gate: a PerUser
  derivation is served for two principals with isolated rows and zero
  client derived wire writes; flag-off parity holds.
- **C2 — session lanes:** lane grants with per-lane fencing, session lane
  lifecycle, session-rank claims; prerequisite: the Phase 3 feed (§6).
  Gates: a PerSession derivation settles under its own session's lane grant
  regardless of which principal's commit caused the recompute; a foreign
  session's client never matches the claim and its state is never readable
  from the lane; the lunch-poll placement guard passes; settlement latency
  with ≥3 concurrent session lanes stays within the agreed budget (§4);
  and `claim-context-mismatch` lease-fence rejects return to the placement
  guard's hard-zero set (the R7 tolerance ends here — session-context runs
  now have a lane to route to).
- **C3 — cross-space reads** (vector basis, foreign wake via the
  foreign-readers index, ACL-checked foreign point reads, foreign
  authorization generations — all defined over the cross-engine protocol,
  with the in-process and co-hosted transports both exercised). **Pre-ship**
  (owner decision, 2026-07-15). Gates: a two-space read chain settles with
  a vector basis and drops the overlay exactly once — identically over
  both transports; a foreign ACL revocation while idle revokes the claim;
  a revocation between the foreign read and the home apply settles the
  attempt unserved.
- **C4 — cross-space writes** (dual leases + the coordinated-commit
  protocol §5 requires as its reviewed entry prerequisite) — explicitly
  last; may be re-scoped after C3 experience.

## 8. Residual client-authoritative register

§1's thesis is that carve-outs bite twice: once as missing coverage and
once as what-is-carved-out classification complexity. This register keeps
every residual exclusion honest. The structural claim to hold each entry
to: after C0 and this design, **every membership test below is a cheap,
local check — an actionKind, a string prefix, a summary-presence bit, a
registry lookup, or a per-address space/scope compare. None requires
following links or proving a negative, and the client never performs any
of them** (clients route purely by claims). An entry that stops satisfying
that claim is a design bug.

| # | Excluded from server authority | Membership test | Resolves via |
| --- | --- | --- | --- |
| R1 | Event handlers (all user intent) | `actionKind === "event-handler"` | Phase 5 signed events; until then §B.3's prediction window persists (counted) |
| R2 | Render/UI effects | effect kind + render surface | D-projector mode, deliberately unscheduled |
| R3 | Unverified implementations (no verified provenance, so no `impl:` fingerprint) | fingerprint prefix | **defect class, target zero** (owner, 2026-07-15). **Diagnosed 2026-07-15**: the population is raw builtins and nothing else (`map`/`wish`/`ifElse`; `ifElse` is structural — JSX conditionals lower to it); authored code is fully provenance-covered (zero `cf:module/` rejections). Fix: static `cf:builtin/<id>:v1` identity for every canonical-registry builtin, then per-builtin computation descriptors — plan §4.6 W2.11/W2.15 |
| R4 | Actions without a complete scope summary | summary-presence bit | **defect class, target zero** (same ruling). **Diagnosed 2026-07-15**: five offenders, two causes — the certificate gate rejects opaque/passthrough *reads* that post-C0 no longer need bounding (three read-only computeds), and the direct `lift()`/`derive()` builder form has no certificate path at all (both backlinks lifts). One (`computeIndex`) has a data-dependent write surface and is served as a **materializer** — envelope-granular write bounds derived per-run from resolved inputs, idle-priority scheduling (owner, 2026-07-15; no pattern redesign). Fix: plan §4.6 W2.12–W2.14, W2.16 |
| R5 | Builtins outside the server registries | static registry lookup | explicit worklist (owner, 2026-07-17), replacing "as needed"; **kind corrections per the client-passivity P2.0 audit (CP6, 2026-07-26)**: effects lacking a server implementation — `llm`, `sqliteQuery` (broker implementations), and `streamData` (performs direct fetch egress; misregistered as a computation until P2.0 — the runtime kind is now `isEffect: true`, pinned by `builtin-effect-registry.test.ts`); computation builtins lacking descriptors — `llmDialog` (orchestrates effect-classified llm nodes, no direct egress of its own — the CP6 runtime-hole claim was refuted, so it STAYS a computation), `compileAndRun`, `sqliteDatabase`, `navigateTo`, `inspectConfLabel` (W2.15-shape descriptors, priority now **crossing-weighted** per CP10 — mid-chain unservables outrank leaf incidence). `wish` is R13 |
| R6 | Cross-space **writes** (until C4 + coordinated-commit design); cross-space **reads resolved through C3** | per-address space compare | **Cross-space READS landed with C3** (2026-07-18/23, implementation-plan Phase 4): the cross-engine seam is a host↔host protocol (engines passive; §5's wording amended here) with mirror/dirt carriage, per-(space,principal) authorization epochs, foreign-readers wake index, ACL-checked foreign point reads, and the vector input basis, exercised identically over the in-process and co-hosted transports (panel amendments C3A1/C3A7/C3A13/C3A21). C3 was pre-ship (owner, 2026-07-15); before it, shipping evaluation used single-space cases only. Cross-space WRITES stay client-authoritative until C4's dual leases + coordinated commit |
| R7 | user/session contexts before their rank enables (C1/C2 staging) | lattice rank | C1/C2 shipping; temporary by construction. **Both ranks' mechanisms are landed (C1 2026-07-17, C2 complete 2026-07-18 — plan Phase 4), so what remains of this row is staged rank-dial *enablement* (§6 rollout sequencing), not construction.** Observable pre-C2 as counted `claim-context-mismatch` lease-fence rejects (a space claim whose run's context floor evaluates above space is fenced by design; the client computes fail-open — measured ~1 per few flag-on default-app runs, 2026-07-15). The placement guard tolerated exactly this cause until C2; its return to hard-zero was the named C2 acceptance criterion, and **the tolerance is retired (C2.10, 2026-07-18)**: the guard's tolerated registry holds only the two by-design drain causes, and every mismatch counts as unexpected again (plan row C2.10 carries the evidence) |
| R8 | User-lane work while the principal has zero sessions | host lane state | resolved for v1: session-anchored (simplest); the later delegation design restores offline continuation correctly and owns its consent question |
| R9 | Spaces owned by the legacy background service | host exclusion lock | not in use (owner, 2026-07-15); the exclusion interlock stays as a defensive lock and registry unification is deprioritized |
| R10 | Client compute for claimed actions (N× speculation) and graph-query subscription serving | — (not a classification; standing machinery cost) | Phase 3 feed + G17 suppression, gated on closure coverage data |
| R11 | Accepted reconciliation windows: §B.3 prediction, §B.4 scalar basis, §5 vector basis | — (counted divergence, not exclusions) | B.3 closes with Phase 5; basis windows accepted and counted |
| R12 | Effect builtins at user/session rank (amendment A8's computation-only restriction on scoped lanes) | `actionKind === "effect"` ∧ lane rank above space | **RESOLVED (C2.8 landed, 2026-07-18)**: session lanes and user lanes with a connected anchor perform builtin egress under the lane grant per resolved OQ6 — the A8 conjunct is lifted at the classifier, engine admission, issuance dial, and executor wire; the three sponsor-keyed gates are lane-conditional (space keeps §B.5's causal-actor consent byte-identically); the broker executes under the host-derived LANE acting identity and is authorized by the live lane grant at the bound generation. The only residual is *offline* egress under standing keys — a scoped-lane effect with zero connected sessions never claims (no grant, no claim; pinned) — which rides Open question 1 where the consent question genuinely lives. This row existed because the exclusion previously lived only in a C1.5a parenthetical — a §8 honesty-contract violation |
| R13 | `wish` (resolver semantics; static identity but no descriptor) | builtin id lookup | plan W2.15b (owner, 2026-07-17) — descriptor shape decided by the resolver contract; measured ×4 in the flagship fixture, so a real coverage hole, not a corner |

Engineering debt riding alongside (no decisions): the owed deterministic
fixtures landed with C1.10, but the Fable commit review (2026-07-17)
found two of them non-binding — the shrink-race fixture fakes the race
behind a FakeWorker and pins a diagnostic code production never emits
(FB4), and the cross-lane pending-read fixture shadow-routes the foreign
version so the A16 machinery it names is uncovered (FB5); both are
repair-wave items (plan FW7 — landed 2026-07-17: both fixtures rebuilt
through their real seams with guarded-bug discrimination). The
stale-confirmed-read conflict retry
cost remains (re-measure after the feed).

## 9. Open questions

1. **Resolved (owner decision, 2026-07-15) — user-lane authority at zero
   sessions:** ship the simplest form now — session-anchored, no new key
   material, the lane sleeps when the user is fully offline. Proper
   delegation later fixes this correctly (offline continuation, revocation
   surface, consent UX — including offline egress consent, folded here
   from the former Open question 6); that later design is where CFC owners
   weigh in.
2. **Promotion cadence:** narrowing is evidence-driven and immediate
   (unchanged); a new fingerprint's trusted summary is trusted immediately.
   That trust is safe for *authority* solely because the execution firewall
   re-validates every actual address per commit and scope keys are
   host-resolved — a wrong summary wastes work, it cannot leak or
   mis-write. The residual is thrash: context floors are fingerprint-keyed,
   so every code change replays the narrowing cascade (one broad-lane run
   plus per-session firewall rejections and claim churn on a hot
   session-context action). Recommendation: record a per-(pieceId,
   actionId) narrowing *hint* consulted as a starting-lane policy — never
   as authority — to bound the replay.
3. **Session-lane admission control:** per-Worker lane count is bounded by
   connected sessions, but a space with hundreds of sessions needs a lane
   budget (G18 territory). Cheap v1: LRU-park session lanes beyond a cap;
   parked session lanes are correct by construction (client remains
   authoritative for anything unclaimed/unserved).
4. **Resolved (owner decision, 2026-07-15) — sequencing.** The feed starts
   after C0 measurement confirms coverage on dogfood spaces; C1 runs in
   parallel (different subsystems). C2 waits for the feed, which is on its
   critical path (§6). Work continues on the Phase 0–2 implementation
   branch rather than merging first.
5. **Lane placement: N lanes in one Worker vs Worker-per-lane-group.**
   One Worker serializes all lanes on one thread (§4) but keeps §6.1's
   one-lease-per-branch/space topology. Worker groups would parallelize
   session lanes at the cost of a per-group lease/fencing design and
   shared-cache loss. The C2 latency gate (§4) decides whether this
   question must be answered before or after first enablement.
6. **Resolved (spec-owner review, 2026-07-15) — scoped-lane builtin
   egress.** Foreign-caused recomputes perform egress under the lane
   grant: a scoped builtin is the user's own standing side-effect reacting
   to anyone's data, exactly as their client executes it today, with the
   same session-connected exposure window (§3). §B.5's causal-actor rule
   is confined to the space lane, whose executing identity is an unrelated
   volunteer sponsor. The offline extension (standing keys firing with no
   session open) is consent territory and rides Open question 1.
   Implementation timing (owner, 2026-07-17): plan C2.8 is a **C2 exit
   gate, pre-ship** — not a floating follow-on; the exclusion was tracked
   as register row R12 until it landed. **Landed 2026-07-18 (plan C2.8;
   R12 resolved)** — only the offline residual remains, riding OQ1.
7. **Resolved (spec-owner review, 2026-07-15) — narrow-to-wide writes need
   no carve-out.** Lift output widening is a scope-naming self-redirect
   link, identical across lanes by construction (links never encode the
   DID or session id), so concurrent lanes converge rather than compete
   (§4). Value widening is the handler path, which is per-event at its
   origin and never lane-recomputed. No scoped-cell semantics change is
   required.

## 10. Parent-document edits owed by this design

Landing with **C1**: README §5.B.1's reconnect contract changes from "a
complete claim snapshot" to "a complete snapshot of the claims this session
routes" (§2 context-scoped delivery); implementation-plan W2.1's
implemented-status text is amended to record chain-scoped routing
superseding exact-contextKey matching. (Landed with C1.11. C2 owes no
parent edit of its own: the C1.11 sentence was written against §2's full
chain-scoped contract, and C2.6's named-session delivery narrowing made
its session half literally true — a reconnect snapshot now carries
exactly the claims the session routes at every rank; verified at C2
closure, 2026-07-18.) Landing with **C3** (landed with C3.11, 2026-07-23): README §6.8's
cross-space text is replaced by the cross-engine protocol contract (§5) —
the host↔host seam, the C3A13 link-authoritative trust statement, the
co-hosted transport and its low-latency/reliability assumptions, and both
built transports (in-process + co-hosted); README §9 gap-register rows are
added for the geo-distributed transport (G19, undesigned) and for
per-stamp signatures (G20, the C3A13 deferral), and G9's status records
reads landed / writes-C4; the R6 register row (§8) and the §5 seam wording
(host↔host, engines passive — decision #1) and the §7 sketch-table
servability row are amended here; and the C3A19 settlement-metadata ruling
(§5) is recorded as an explicit owner decision. The clauses this design's
C3 gate names are verified clause-by-clause, green over both transports, at
the memory + runner integration levels; the composed default-run two-space
patterns gate
(`packages/patterns/integration/server-execution-cross-space-gate.test.ts`,
transport-parameterized over the in-process and co-hosted harnesses) is the
top-level acceptance owed by C3.11.
