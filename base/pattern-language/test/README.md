# Pattern language reference tests

The [Rust compiler](../../../runtime/core/compiler/) builds executable plans for
`cf check`, `cf test` and `cf serve`. These tests compare it with strict
TypeScript and with JavaScript. Run the type agreement check from the repository
root with
`deno run -A --frozen base/pattern-language/test/harness/agreement.ts`.

## Compiled programs

[`compare.test.ts`](harness/compare.test.ts) runs programs through `cf test` and
compares what they give with JavaScript. It builds `cf` first, or uses the one
in the directory that `CF_TEST_BIN_DIR` names.

- **Fixtures.** The [syntax](harness/syntax-matrix.ts),
  [library](harness/stdlib-matrix.ts) and
  [authoring](harness/authoring-matrix.ts) matrices hold one small module for
  each construct. `admitted` states the value of its `probe()`, which runs in a
  handler and in a live view. `stepped` gives `cf test` steps for a module that
  exports a pattern. `typed` marks a module that only the type agreement check
  uses.
- **Generated functions.**
  [`generated-functions.ts`](harness/generated-functions.ts) writes functions
  over scalars and arrays and calls each one with drawn arguments.
- **Generated queries.** [`generated-queries.ts`](harness/generated-queries.ts)
  writes queries over a stored collection and reads each one again after every
  event.

The compiler refuses some fixtures. [`refused.tsv`](harness/refused.tsv) lists
them with their diagnostics, and the test fails when the list is out of date.
Review the difference after rewriting it:

```sh
deno run -A --frozen base/pattern-language/test/harness/compare.ts --record
```

To compare more generated programs than the test does, choose another seed:

```sh
deno run -A --frozen base/pattern-language/test/harness/compare.ts --seed 7 --functions 2000 --queries 2000
```

## Binary plans and locks

The Rust tests check the wire format against the bytes in
[`runtime/core/ir/vectors/plan/`](../../../runtime/core/ir/vectors/plan/README.md).
TypeScript does not decode a plan. To check a compiled plan from a script, run
the [`plan_facts`](../../../runtime/core/compiler/examples/plan_facts.rs)
example, which prints selected facts as JSON.

Read `root.lock` with `JSON.parse` and the `PlanLock` type to resolve permanent
IDs, and write an empty lock with `emptyPlanLock`. Within the package, import
both from [`./plan/lock.ts`](plan/lock.ts). Other packages' tests and benchmarks
import `PlanLock` and `emptyPlanLockForTestingOnly` from
`@commonfabric/pattern-language/for-testing-only`.

The Rust Topics scale test reads prepared fixtures with read-only permissions.
From the repository root, run
`deno run -A --frozen base/pattern-language/test/harness/topics-scale.ts --prepare`
before the test to compile the survey and mapped board into `topics-scale/`
under the Cargo target directory. This defaults to `runtime/core/target/`. If
you set `CARGO_TARGET_DIR`, use the same value for preparation and testing.
