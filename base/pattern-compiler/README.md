# Compiled-row plain evaluation

Import the harness from `@commonfabric/pattern-compiler`. For authored code,
pass the JavaScript or TypeScript function expression as source to
`evaluatePlainSource` and list its unguarded inputs in parameter order. The
harness forwards those inputs unchanged when they are all available. It
evaluates `<`, `<=`, `>`, `>=`, and default array sorts using LANG-75 code-point
ordering for strings, including unpaired surrogates. Source expressions are
trusted test code and execute with the test process's access.

```ts
import { evaluatePlainSource } from "@commonfabric/pattern-compiler";

const visible = [{ name: "Aster", count: 3 }];
const names = evaluatePlainSource(
  [visible, 2],
  `(rows: { name: string; count: number }[], minimum: number) =>
    rows.filter((row) => row.count >= minimum)
      .map((row) => row.name)
      .toSorted()`,
);
```

Use `evaluatePlain` for an existing JavaScript fixture callback. Callback
operators follow JavaScript's ordering. The harness also exports
`compareCodePoints` for explicit comparisons in those callbacks.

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
row object and field path, and pass the kernel's integrity comparison as
`meetsIntegrity`. A missing label supplies no evidence. For an authored
`hasIntegrity(value)` call, pass `context.integrityGuard(resolve)` as the third
argument to either evaluation function. The fixture's resolver supplies the
guarded read's originating row, field path, and the integrity requirement erased
by TypeScript. Equal field values can have different labels, so resolve the row
from the read's provenance. Use
`context.readRows(occurrences, { mode, checks })` for a row-set read with
required integrity. Each occurrence supplies either the viewer's row or its
unavailable reason, plus the owning schema's permission to skip. Strict mode is
the default. Skip mode drops refused occurrences whose schema permits it. The
resulting rows retain their input order and object identity.

Run `deno task test` from this package to verify the harness.
