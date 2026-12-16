# Compiled row runtime CFC conformance

The compiled row runtime implements a subset of the CFC decisions in
`commonfabric/specs`. It makes **no deployment claim** for the trusted render,
runtime propagation or precise reference profiles. This statement covers the
Rust engine and its row client. The cell runtime has separate enforcement
points. The checklists below follow §§18.4.4 and 18.6.4 of
`cfc/18-runtime-implementation-profiles.md`.

## Kernel correspondence

The public decisions in
[`decisions/mod.rs`](../../../runtime/core/kernel/src/decisions/mod.rs) and
[`exchange.rs`](../../../runtime/core/kernel/src/decisions/exchange.rs) identify
their specification functions by section and digest.

| Operation  | Implemented decision                                                                                                           |
| ---------- | ------------------------------------------------------------------------------------------------------------------------------ |
| Label join | Concatenate confidentiality conjunctions and meet hereditary integrity witnesses (§3.1).                                       |
| Read       | Construct a principal from the clock and authenticated facts. Satisfy an alternative in every confidentiality clause (§4.4.5). |
| Write      | Check the confidentiality ordering, required witness coherence and writer identity (§§8.12, 8.10, 8.15).                       |
| Exchange   | Derive a transformed label for an operation and check rule matches and endorsed transformations.                               |

Run `deno task check-cfc-correspondence` to check source citations and the
function digests against the committed specification snapshot. A successful
check establishes the references. The host still has to supply all consumed
labels, current facts and the correct operation identity.

## Trusted rendering (§18.4.4)

- **Predicate and evidence.**
  [Review commit](../../../runtime/core/kernel/src/trusted.rs) checks signed
  gesture evidence against a session-owned nonce record and current state.
  Evidence identifies the plan, template, action, instance, row, positions,
  disclosed values by digest, user inputs and time. Missing records, stale state
  or a digest mismatch prevent the action. A replacement disclosure requires
  authorization.
- **Text and attribution.**
  [Row controls](../../../runtime/row-client/src/bindings/controls.ts) and
  [UI registration](../../../runtime/ui/src/v2/row-components.ts) select
  elements. The trusted text registry is empty. There are no approved visible
  text sinks or chrome exceptions inside a strict boundary. Text nodes,
  Markdown, attributes and component properties in the
  [renderer](../../../runtime/row-client/src/render/sinks.ts) are ordinary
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
- **Events.** [Change triggers](../../../runtime/core/exec/src/rules/trigger.rs)
  join both sides of matched changes before coalescing and check flow. A
  universal join of trigger reads into the program counter is unverified. Where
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

| Area   | Requirement numbers    |
| ------ | ---------------------- |
| ADDR   | 15, 17                 |
| CORE   | 102                    |
| FOLLOW | 7, 28, 37, 43          |
| IDENT  | 1–20, 22, 23, 26       |
| LABEL  | 80, 92–95, 97, 100–102 |
| LIFE   | 19, 22, 24, 72         |
| READ   | 16                     |
| SHARE  | 3, 4, 9, 11, 14, 16    |
| SPACE  | 10–16, 18, 23, 25      |
| XSPACE | 21, 22, 34             |
