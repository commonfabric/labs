# Runtime CFC conformance

The runtime implements a subset of the CFC decisions in
`commonfabric/specs`. It makes **no deployment claim** for the trusted render,
runtime propagation or precise reference profiles. This statement covers the
Rust engine, its row client and the Rust harness. The checklists
below follow §§18.4.4 and 18.6.4 of
`cfc/18-runtime-implementation-profiles.md`.

## Kernel correspondence

The public decisions in
[`decisions/mod.rs`](../../../runtime/core/kernel/src/decisions/mod.rs),
[`exchange.rs`](../../../runtime/core/kernel/src/decisions/exchange.rs) and
[`release.rs`](../../../runtime/core/kernel/src/decisions/release.rs) identify
their specification functions by section and digest.

| Operation  | Implemented decision                                                                                                           |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------ |
| Label join | Concatenate confidentiality conjunctions and meet hereditary integrity witnesses (§3.1).                                       |
| Read       | Construct a principal from the clock and authenticated facts. Satisfy an alternative in every confidentiality clause (§4.4.5). |
| Write      | Check the confidentiality ordering (§8.12.4), the target's integrity floor (§8.12.4.1) and writer identity (§8.15).            |
| Exchange   | Check endorsed transformations. Release nonempty clauses only when all alternatives are released, then add alternatives (§4.4.5). |
| Reviewed release | Widen each clause that the person holds by the audience of the receiving path (§8.12.7, route 3). Nothing calls it. |
| Writer reauthorization | Preserve required gestures on each retained writer set (§8.15.12). |

The integrity floor is matched by `integrity_satisfies_floor` in
[`integrity.rs`](../../../runtime/core/kernel/src/integrity.rs) against one
label at a time, on writes and on reads that require integrity. The decision
`verify_required_integrity_coherent` (§8.10.3) has no caller outside the
kernel's tests. The runtime therefore does not check that several labels
consumed under one requirement share a witness.

The writer decision takes the two explicit writer sets for one local target.
`verify/src/upgrade/writers.rs` classifies paired controls and writer sets.
`verify/src/upgrade.rs` matches owned targets by stable identity and checks
the remaining policy independently. The source save and replay paths in
`exec/src/space_instance/admin.rs` and the release paths in
`server/src/follow/stage.rs` and `exec/src/space_instance/following/cutover.rs`
supply commit-time admission and install the verified successor atomically.
The standalone upgrade path checks succession and commits the generation in
`exec/src/upgrade/`. All paths are under `runtime/core/`.

Run `deno task check-cfc-correspondence` to check source citations and the
function digests against the committed specification snapshot. A successful
check establishes the references. The host still has to supply all consumed
labels, current facts and the correct operation identity.

## Reviewed writes and confidentiality

A UI contract checks the event that modifies a field (§8.15.9). A write
can also require integrity carried from a saved value. The server stores the
executor's combined label with the row and consumes the gesture in that
transaction. Neither check widens the audience. Reauthorizing writers at
an update leaves read restrictions in force.

The [label dictionary](../../../runtime/core/kernel/src/dictionary.rs)
uses the viewer's facts for access. For a write, it evaluates exchange
without those facts and checks the result against the destination's
ceiling (§8.12.5). A space reader rule alone cannot authorize a copy into
a public field. The [module rule forms](../../../runtime/core/compiler/README.md#module-exchange-declarations)
do not express a release of a roster-restricted value by a reviewed
gesture. A new copy for a wider audience (§8.12.7, route 3) needs release
authority for each restriction that would block the copy (§5.3.3).

## Trusted rendering (§18.4.4)

- **Predicate and evidence.**
  [Review commit](../../../runtime/core/kernel/src/trusted.rs) checks signed
  gesture evidence against a session-owned nonce record and current state.
  Evidence identifies the plan, template, action, instance, row, positions,
  disclosed values by digest, user inputs and time. Missing records, stale state
  or a digest mismatch prevent the action. A replacement disclosure requires
  authorization. For a paired control, the verifier checks its static action,
  surface and ordered integrity names against the write contract (§8.15.9).
  The verified template declares its own bindings (CLIENT-70). A matching
  name alone supplies no evidence of a gesture.
- **Text and attribution.**
  [Row controls](../../../runtime/client/src/bindings/controls.ts) and
  [UI registration](../../../runtime/ui/src/v2/row-components.ts) select
  elements. The trusted text registry is empty. There are no approved visible
  text sinks or chrome exceptions inside a strict boundary. Text nodes,
  Markdown, attributes and component properties in the
  [renderer](../../../runtime/client/src/render/sinks.ts) are ordinary
  display output. Template holes and row identifiers do not carry a verified
  source-cell reference and label through every component. No
  `authored-by(subject)` guarantee or trusted badge follows from that output.
- **Failure and membership.** The review digest does not commit ambient
  text-integrity policy as a `RenderRef` snapshot. The client has no general
  blocked-text placeholder for that profile. Withhold trusted attribution.
  Cross-space render ACL enforcement for this profile is **off**. The client
  does not implement a synchronous snapshot of declared remote ACL membership
  with reactive invalidation. Local residency supplies no membership proof.
  Server delivery checks remain independent of this missing render guarantee.

## Runtime propagation (§18.6.4)

- **Source-entry caveats (§3.1.8, §4.1, §10.1).** The row profile declares
  a public source-entry reference and a kind. A labeled display accepts the
  declared prompt kinds as data, with the label intact. The single-loop
  harness admits those kinds as quoted inputs under §18.3. An ordinary
  ceiling still requires the same clause. The profile implements no
  screening, disclosure-based discharge, optional issuer or web-page
  source. The picture-specific display rule of
  [specs#170](https://github.com/commonfabric/specs/pull/170) remains pending.

- **Relevance and exclusions.** The
  [store](../../../runtime/core/store/src/labels/mod.rs) resolves label classes
  for rows, fields, links, suppliers, requirements, existence and index
  visibility. It loads and interns classes and resolves their IDs when
  processing labeled data. There is no per-document relevance flag, explicit
  force site, verifier-internal address exclusion or marked destination-read
  scope in this model. No exemption from either consumed set or guarantee of
  write-set invisibility to lower-level observers is claimed.
- **References.** Stored link, supplier and requirement slots alone cannot
  establish consumption of every selection and membership restriction. Omission
  of either on dereference under-taints the result. Precise reference
  conformance (§18.7) is open.
- **Integrity and enforcement.** The general integrity stage is hereditary meet.
  Operation-specific exchange support does not establish full `TransformedBy`
  propagation. The engine has fixed checks for access, the store write floor,
  trigger flow and policy evaluation where those paths invoke the kernel. It has
  no deployment-wide §18.6.3 ladder setting or independently switchable
  auxiliary dials. No transition or full enforcement across that matrix is
  certified.
- **Persistence.** Equal canonical factored labels reuse an interned class ID.
  This does not establish a physical no-op for every unchanged value, label and
  schema hash tuple. The §4.6.4 persistence guarantee remains open.
- **Events.** The [server](../../../runtime/core/server/src/directory/application/event/issues.rs)
  evaluates the [trigger query](../../../runtime/core/exec/src/issues/trigger.rs)
  for a rule and sends its labeled argument under a key that has no marker.
  A universal join of trigger reads into the program counter is unverified. Where
  that join is absent, scheduling can disclose about one bit per change.
- **Observations.** Row existence and index visibility have dedicated slots. No
  general wildcard coverage for arbitrary containers or cross-space metadata
  confidentiality is claimed. Missing class entries can disclose existence.
  Delete and re-create coverage remains unverified. Retaining old existence
  evidence over-taints departed history. Omitting the new attempt's join
  under-taints creation and precludes conformance.

## Open rulings

The following `RULING-PENDING` requirements await a decision in
`commonfabric/specs`. Run `deno task check-ruling-markers` for the individual
sites. A marker records an open question and confers no approval.

| Area | Requirements with markers |
| --- | --- |
| ADDR | 17 |
| CLIENT | 20, 89 |
| CORE | 102 |
| FOLLOW | 7, 28, 43 |
| IDENT | 2, 3, 4, 5, 6, 7, 8, 10, 14, 15, 17, 18, 19, 20, 22, 26 |
| LABEL | 80, 92, 93, 94, 95, 100, 101, 102, 104, 105 |
| LANG | 122 |
| LIFE | 22 |
| READ | 16 |
| SHARE | 3, 9, 11 |
| SPACE | 11, 12, 13, 14, 15, 18, 25 |
| XSPACE | 21, 22, 34 |

## Deviations and retirement

The Rust harness fixes the enforcement mode at session creation and refuses
a different mode on resume. Explicit `observe` and `disabled` sessions report
reduced assurance. No integration requires a fallback to `observe`. The
[AH-CFC-15 correspondence](../agent-harness/04-cfc-spec-correspondence.md)
requires an owner and a retirement condition for any such deviation.

A command sink is a host commitment. The host checks the actual destination,
stores the posted label with the value and returns it on reads. An incomplete
label requires at least the join with the declared destination. A command
granting lasting authority must declare an integrity requirement. The harness
cannot establish these host properties.

Under §18.3.1.1, the server keeps the evidence of a press with the exact
text in a declared command field (LABEL-129). It sends that evidence only
to runs whose chain of events the press began. The worker checks the
subject and text, and the harness store records the capture for one turn
(RUN-15). Separate harness stores do not share this record.

In both `enforce-explicit` and `enforce-strict`, a change that stays inside
the fabric needs no direct command. The server checks the write with the
limits of the conversation and the inputs passed by handle. For an outgoing
call the kernel checks the recipient first. A change outside also requires
a verified direct command of this turn, including when a Fabric verb can
cause the change. Declaring a sink grants no authority. A server worker
requires an enforcing mode. A personal session in `observe` records gaps
and lets the call proceed. The server still checks its own writes.
See [AGENT-29, AGENT-30 and AGENT-56](26-agent-harness.md).

| Deviation | Owner | Retirement condition |
| --- | --- | --- |
| Trusted text and attribution | Row client maintainers | Verify source references, policy snapshots and blocked output at every display boundary. |
| Cross-space render ACL | Row client maintainers | Check a synchronous membership snapshot and invalidate it on change. |
| Consumption, exclusions and references | Store maintainers | Verify consumed sets, selection and membership at every dereference, including destination reads. |
| Integrity propagation and enforcement settings | Engine maintainers | Verify transformed integrity and all enforcement modes and transitions. |
| Witness coherence of input requirements | Engine maintainers | Check each requirement that covers several consumed labels with the coherence decision (§8.10.3). |
| Viewer evidence between servers (XSPACE-17) | Server maintainers | Replace the forwarded session in `cf-peer/1` with a statement by the viewer that names the consumer server, the export and an expiry. |
| Display of a remote export after a revocation (XSPACE-50) | Server maintainers | Apply the ruling on [a mirror held under a lease](12-across-spaces-and-servers.md#rulings-needed). Until then a consumer server shows an image until the source's message arrives, or for 15 seconds after the last confirmed renewal was sent. |
| Persistence | Store maintainers | Demonstrate physical no-ops for unchanged value, label and schema tuples. |
| Trigger reads | Executor maintainers | Verify every trigger read joins the program counter. |
| Existence and index observations | Store maintainers | Verify wildcard, cross-space and delete and re-create cases against the specification. |
| Open rulings listed above | Maintainers of each listed subsystem | Implement each ruling, verify its correspondence and remove its marker. |
| LABEL-101 prompt binding | Kernel maintainers | Implement and test the ruled capture predicate. |
| LABEL-102 external ingest | Kernel maintainers | Implement and test the ruled ingest predicate. |
| IDENT-26 worker request binding | Harness worker maintainers | Verify the worker against the ruled request binding. |
| [specs#166](https://github.com/commonfabric/specs/pull/166) outgoing calls, releases and command evidence (AGENT-30, AGENT-56) | Kernel and harness maintainers | Align the transfer check and audit with the ruling and proof, or remove the pending rule if declined. |
