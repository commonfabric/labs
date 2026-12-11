---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Records the first T-PLAN-22 diagnostics and the remaining L.9 acceptance work."
---

# Source diagnostics for query observations

The [earlier portable flow-check record](2026-12-10-compiled-row-stream-and-branch.md)
documents the injected kernel classifier. This follow-up used that same
classifier for the declared audiences of exported outputs. It followed PLAN-48
and PLAN-84 by distinguishing returned values from the inputs that control
presence, order, and count.

The acceptance fixture evaluated three exports with public output ceilings:

- A restricted predicate changed the count. The diagnostic was on the aggregate
  and pointed to the predicate.
- A different restricted predicate changed which public names appeared. The
  diagnostic pointed to that predicate.
- A restricted integer changed the order of public names. The diagnostic
  pointed to the comparator's order key.

The same fixture allowed an unfiltered count, a group count by a public
column, a public name projection in stable key order, and a filtered count
exported to a matching declared audience. That separation corresponds to
LABEL-36 and LABEL-37. The declared verdict comes from the portable flow
checker. Stored labels, grants, and the caller's runtime context keep the
effective verdict unresolved when they can matter.

The acceptance command is:

```sh
deno run --frozen --allow-read --allow-env runtime/core/workloads/check-flow-report.ts <default-core.wasm>
```

It uses the actual compiler and the portable kernel export. The predecessor
failed on the missing count output site. The implementation passed the three
observations, the positive controls, the prior write fixtures, and the existing
flow reports for all four trial workloads.

The report uses the prototype compiler's typed subset and explicit output
policies. The whole-tree checker gate and exact derivations for protected
joins, arbitrary query composition, and inferred relation-existence labels
remain open. The ordinary executable compiler still refuses the fixture's
confidential relation declarations. PLAN-82 and LABEL-88 protected commit
attribution need an executing labeled path that supplies a labeled refusal
with the function and instruction and checks the caller's ability to read it.
The existing operator debug map covers request-only guards. The HTTP
regression keeps that map and the guard's coordinates out of ordinary responses.
