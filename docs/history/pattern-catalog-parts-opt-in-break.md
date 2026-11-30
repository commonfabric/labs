---
status: historical
created: 2026-11-30
archived: 2026-11-30
reason: "Record of the deliberate contract break taken when the pattern catalog's page requests stopped asking for standalone entries and started asking for parts instead, so that its default listing is the standalone one a person choosing what to place sees first."
---

# Pattern catalog: standalone by default, parts on request

The catalog contract (`patterns/system/pattern-catalog/pattern-catalog.tsx`)
answered every page with every entry, and a page request could narrow that
with `standalone: true`. Its shared `entries` window held the top entries of
both kinds.

A person choosing what to place is the catalog's caller, and every picker
defaults to standalone patterns with "Show parts too" to see the rest. With
parts in `entries`, a picker could show its default only by filtering that
window, which parts could fill, or by asking a page, which a pattern can do
only in answer to a gesture. So its first load showed few or no standalone
patterns.

The catalog now defaults to standalone: `entries` is the window of top
standalone entries, a page answers with standalone entries, and a request asks
for every entry with `parts: true`. A picker's first load reads `entries`; its
"Show parts too" is a gesture, which sends a page with `parts`.

## What the gate reports

Against `fake-catalog.tsx`'s baseline `20261128T171420Z-E1qb6NGUIvoGAXRe`,
the one that recorded `standalone` on the page request, the pattern-update
proof reports `result.page.standalone: existing result field was removed`.

The gate sees only the removed field. The larger change is one of meaning,
which no gate sees: `entries`, and a page sent with no flag, used to answer
with every entry and now answer with standalone ones, so a caller that sends
no flag no longer gets parts. The only callers are Loom's pattern browser and
its stand-in catalog, which change in the same step.

## Why this could not be done compatibly

Keeping `standalone` would leave a field that asks for what is now the
default, which every reader of the public contract would have to learn means
nothing. The only caller that sent it is a picker built alongside this change,
which moves to `parts` with it, and the fake is a test catalog: no piece built
from it holds requests worth keeping.
