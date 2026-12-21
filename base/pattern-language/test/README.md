# Pattern language reference tests

The [Rust compiler](../../../runtime/core/compiler/) builds executable plans for
`cf check`, `cf test` and `cf serve`. These tests compare native behavior with
strict TypeScript, plain JavaScript and an independent binary plan codec. Run
the type agreement check from the repository root with
`deno run -A --frozen base/pattern-language/test/harness/agreement.ts`.

## Plain evaluation

For authored code, pass the JavaScript or TypeScript function expression as
source to `evaluatePlainSource` and list its unguarded inputs in parameter
order. The harness forwards those inputs unchanged when they are all available.
It evaluates `<`, `<=`, `>`, `>=`, and default array sorts using LANG-75
code-point ordering for strings, including unpaired surrogates. Signed 64-bit
bigint addition faults when its result overflows. Source expressions are trusted
test code and execute with the test process's access.

```ts
import { evaluatePlainSource } from "./plain-eval/source.ts";

const visible = [{ name: "Aster", count: 3 }];
const names = evaluatePlainSource(
  [visible, 2],
  `(rows: { name: string; count: number }[], minimum: number) =>
    rows.filter((row) => row.count >= minimum)
      .map((row) => row.name)
      .toSorted()`,
);
```

Use `evaluatePlain` from `./plain-eval/evaluate.ts` for an existing JavaScript
fixture callback. Callback operators follow JavaScript's ordering. Use
`utf8Compare` from `@commonfabric/text/utf8` for explicit comparisons in those
callbacks.

Use `unavailable({ reason: "pending" })` from `@commonfabric/pattern-language`
and the other reasons to supply unavailable inputs. The harness skips the
expression and returns the highest-ranked unavailable input, keeping source
order among equally ranked reasons. Error, obsolete, and refused rank together,
then pending, then syncing. A callback may capture a guarded input or inspect a
guarded field using `isPending`, `isSyncing`, `isRefused`, `hasError`,
`isObsolete`, `isUnavailable`, or `isReady` (from
`@commonfabric/pattern-language`). Pass a field to `evaluatePlain` directly when
the expression uses it unguarded. Evaluation preserves JavaScript's distinction
between `null` and `undefined`.

For integrity reads, import `createPlainEvalContext` from `./plain-eval/rows.ts`
and call `createPlainEvalContext({ rowLabels, meetsIntegrity })`. Supply labels
keyed by row object and field path, and pass the kernel's integrity comparison
as `meetsIntegrity`. A missing label supplies no evidence. For an authored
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

Run `deno task test test/harness/` from `base/pattern-language/` to verify the
harness.

## Binary plans and locks

The [plan fixtures](harness/plan-codec.test.ts) check the Rust wire format
independently. Within the package, import from `./plan/mod.ts`. Other packages'
tests and benchmarks use the helpers with the `ForTestingOnly` suffix from
`@commonfabric/pattern-language/for-testing-only`.

- Read native executable bytes with `decodeExecutablePlan` and write them with
  `encodeExecutablePlan`. Use `decodeDebugFrame` and `encodeDebugFrame` for
  separate debug attachments.
- Read `root.lock` with `parsePlanLock` to resolve permanent IDs. Write the
  canonical JSON with `serializePlanLock`.

The Rust Topics scale test reads prepared fixtures with read-only permissions.
From the repository root, run
`deno run -A --frozen base/pattern-language/test/harness/topics-scale.ts --prepare`
before the test to compile the survey and mapped board into `topics-scale/`
under the Cargo target directory. This defaults to `runtime/core/target/`. If
you set `CARGO_TARGET_DIR`, use the same value for preparation and testing.
