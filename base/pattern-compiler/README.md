# Compiled-row plain evaluation

Import the harness from `@commonfabric/pattern-compiler`. For authored code,
pass the JavaScript or TypeScript function expression as source to
`evaluatePlainSource` and list its unguarded inputs in parameter order. The
harness forwards those inputs unchanged when they are all available. It
evaluates `<`, `<=`, `>`, `>=`, and default array sorts using LANG-75 code-point
ordering for strings, including unpaired surrogates. Signed 64-bit bigint
addition faults when its result overflows. Source expressions are trusted test
code and execute with the test process's access.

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
`isPending`, `isSyncing`, `isRefused`, `hasError`, `isObsolete`,
`isUnavailable`, or `isReady`. Pass a field to `evaluatePlain` directly when the
expression uses it unguarded. Evaluation preserves JavaScript's distinction
between `null` and `undefined`.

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

## Derived queries

For indexed search, the compiler declares a `Search` index on each source
relation. Every `IndexedSearch` source references the relation's scan node and
its index and supplies that branch's partition arguments and projection. The
collection read records the indexed relations and charges zero relation scans at
the search site. Recomputed search records only relations that feed its receiver
and charges the full relation scans in that receiver's graph.

Both search forms carry each hit's source position and numerical measure
alongside the authored result. Search windows order by descending score or
ascending distance, followed by source order and row identity. The cursor
carries those keys across recomputation. Slices with dynamic bounds use the same
relative-index rules as array slices.

The compiler groups an option-correlated filter once, collects each group's
members in source order, and left joins those groups to the outer options. An
unmatched option receives an empty array. Checked bigint reductions retain their
source order and intermediate overflow behavior.

## Compiling a pattern

Use `compilePattern(program, options)` with an existing strict TypeScript
program, or `compilePatternSource(files, entry, options)` with source strings
and the pinned authoring declarations. A successful compile returns the
executable plan, its canonical bytes, a separate debug frame, the reconciled
lock, and work recorded at source sites. A source refusal returns diagnostics
with end-exclusive spans.

Run the file-based compiler from the workspace root.

```sh
deno run --allow-read --allow-write \
  --allow-env='TSC_*,NODE_INSPECTOR_IPC,VSCODE_INSPECTOR_OPTIONS,NODE_ENV' \
  base/pattern-compiler/src/cli/compile.ts entry.tsx \
  --out-plan entry.plan --out-debug entry.debug --out-lock entry.lock
```

Use `--lock entry.lock` on subsequent compiles. Supplying both `--lock` and
`--out-lock` allows the compiler to update permanent IDs. The `.plan` file holds
the executable frame. The optional debug file is bound to that frame's hash.

The compiler takes one pattern entry. Stored collections supply ordered row
references to handlers and derived queries. A handler can find a row, edit its
fields, remove it, or move it after another live row. A scan in the same event
sees the earlier edits. Statement creation uses the locked allocation site and
records the event principal in the issuer column. Only that principal can edit
or remove the statement.

An integrity requirement can ask for `authored-by` or `represents-principal`.
The reference interpreter checks the requested subject against the evidence on
the stored value. Handler authorization, authorship, and representation have
separate policy slots.

Conditional searches with computed targets rank the rows when the selected
branch runs. For `embed`, the reference interpreter asks the snapshot reader for
the named sink and text. The reader supplies a pending response, an error, or a
vector identified by its model digest. The compiler reports `VIEW-11` when a
projection recomputes over an unbounded input.

The compiler diagnoses unsupported composition bindings at their source.
