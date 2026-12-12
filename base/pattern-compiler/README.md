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
to `evaluatePlain` directly when the expression uses it unguarded. Evaluation
preserves JavaScript's distinction between `null` and `undefined`.

For integrity reads, use
`createPlainEvalContext({ rowLabels, meetsIntegrity })`. Supply labels keyed by
row object and field path, and pass the kernel's integrity comparison as
`meetsIntegrity`. A missing label supplies no evidence. For an authored
`hasIntegrity(row.field)` call in `evaluatePlainSource`, pass
`context.integrityGuard(resolve)` as the third argument. For direct reads
through statically named properties, the harness supplies the originating row
and field path as the resolver's second argument and uses that origin for the
label lookup. A local constant initialized by such a read keeps the value and
origin captured when the declaration runs. Use dot-separated paths for nested
fields and escape literal dots and backslashes with a backslash. The resolver
supplies the integrity requirement erased by TypeScript. For fixture callbacks
and other arguments, the resolver also supplies the row and field path. Use
`context.readRows(occurrences, { mode, checks })` for a row-set read with
required integrity. Each occurrence supplies either the viewer's row or its
unavailable reason, plus the owning schema's permission to skip. Strict mode is
the default. Skip mode drops refused occurrences whose schema permits it. The
resulting rows retain their input order and object identity.

Run `deno task test` from this package to verify the harness.

## Language checking

Use `checkPattern(program)` to check an authored pattern in a TypeScript program
with strict null checking. The checker inspects instantiated callable return
types and individual inferred return branches for invalid stored shapes. It
resolves chained indexed access with the supplied generic arguments and traces
writes through stable local aliases of an object.

## View lowering

View lowering emits empty content for Boolean and undefined children. A child
that mixes Boolean and renderable values needs an explicit conditional. An `&&`
child also needs an explicit conditional if its left operand can render a falsy
value such as zero. Keyed JSX lists use the standard array `map` method with
traced row identity.

Event binding projects captured values from the view row. For event-supplied
arguments, bind scalar values with `Payload` and references with `Handle`. DOM
event names are normalized to their browser spellings. Capture-phase bindings
receive a source diagnostic.
