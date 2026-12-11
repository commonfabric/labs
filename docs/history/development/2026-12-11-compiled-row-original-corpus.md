---
status: historical
created: 2026-12-11
archived: 2026-12-11
reason: "Measured every original cfcheck module against the row compiler."
---

# Original modules checked against the row compiler

The row checker accepted **0 of 477** original entry modules unchanged in
the measured checkout. In the same implementation, all **40 of 40**
purpose-authored playable and sample modules passed their locked row-source
check. The two commands select different source sets. A rewrite passing the
row check does not establish support for the original module.

The command was `deno task -q compiled-row-census`. It used the same entry
selector as cfcheck, covering `patterns`, `connectors/agents/debug-view`
and `connectors/github/activity-view`. Its verdict and diagnostic codes
came directly from the row compiler. It parsed the sources separately to
count functions with executable bodies, including nested functions, once.
A fixture independently counts three handlers, three patterns, two query
providers, two filters and one projection. Function type signatures have
no executable body.

| Observed result | Count |
| --- | ---: |
| Original entry modules checked | 477 |
| Modules accepted by the checker | 0 |
| Modules reporting an unresolved import (TS2307) | 453 |
| Modules reporting a row-lowering diagnostic (Unsupported) | 24 |
| Executable function bodies | 7,438 |
| Bodies with at least one directly located diagnostic | 2,183 |

Across the corpus there were 1,021 unresolved-import diagnostics, 2,843
implicitly typed binding elements (TS7031) and 1,710 implicitly typed
parameters (TS7006). A missing import can cause many later typing
diagnostics. These figures cannot rank missing language features by demand.
A diagnostic was attributed only to the innermost containing function.
A rejected module can stop before its individual handlers are checked.
The other 5,255 bodies therefore have unknown individual status.

The public corpus checker does not yet type the old API as the row language,
check each legacy body in isolation, or produce all of PLAN-74's semantic
categories. L.4 remains partial. No original entry reached the execution
comparison required by M7.9.

[Results for all 477 modules](2026-12-11-compiled-row-original-corpus.json) ·
[Census command](../../../tasks/compiled-row-census.ts) ·
[Independent body count](../../../tasks/compiled-row-census.test.ts)
