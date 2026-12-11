# Compiled-row plain evaluation

Import the harness from `@commonfabric/pattern-compiler`. Pass an ordinary
JavaScript function that computes a derived value and list its unguarded inputs
in source order. Reuse the function from the pattern source when it is a module
helper. The harness forwards those inputs unchanged when they are all available.

```ts
import {
  compareCodePoints,
  evaluatePlain,
} from "@commonfabric/pattern-compiler";

interface Sample {
  name: string;
  count: number;
}

const summarize = (rows: Sample[], minimum: number) =>
  rows.filter((row) => row.count >= minimum)
    .map((row) => row.name)
    .toSorted(compareCodePoints);

const visible = [{ name: "Aster", count: 3 }];
const names = evaluatePlain([visible, 2], summarize);
```

Use `compareCodePoints` for string comparisons and as the comparator for
code-point sorts. A call site that uses JavaScript's built-in string ordering
needs an explicit comparator in its fixture expression.

Use `unavailable({ reason: "pending" })` and the other reasons to supply
unavailable inputs. The harness skips the expression and returns the
highest-ranked unavailable input, keeping source order among equally ranked
reasons. Error, obsolete, and refused rank together, then pending, then syncing.
A callback may capture a guarded input or inspect a guarded field using
`isPending`, `isSyncing`, `isRefused`, `hasError`, or `isObsolete`. Pass a field
to `evaluatePlain` directly when the expression uses it unguarded. Ordinary
`undefined` remains a value.

For integrity reads, use
`createPlainEvalContext({ rowLabels, meetsIntegrity })`. Supply labels keyed by
row object and field path, and provide the integrity comparison for the fixture.
A missing label supplies no evidence. Use
`context.hasIntegrity(row, field, requirement)` for a guard. Use
`context.readRows(occurrences, { mode, checks })` for a row-set read with
required integrity. Each occurrence supplies either the viewer's row or its
unavailable reason, plus the owning schema's permission to skip. Strict mode is
the default. Skip mode drops refused occurrences whose schema permits it. The
resulting rows retain their input order and object identity.

Run `deno task test` from this package to verify the harness.
