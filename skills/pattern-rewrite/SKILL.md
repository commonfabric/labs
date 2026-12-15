---
name: pattern-rewrite
description: Rewrite one owner-selected Common Fabric pattern for the compiled-row runtime. Use for M11 migrations, checking authoring types and native plans, or proving parity with the original's tests and delivered gestures.
---

# Rewriting one pattern

## What must survive

Start with the owner's brief, the original under `patterns-legacy/`, its unit
and integration tests, and the census findings for that entry and its imports.
To refresh a finding on trusted sources, run
`deno run -A --frozen base/pattern-compiler/src/cli/census.ts --json <original>`.
This transition census uses the TypeScript compiler and builds the kernel for
`wasm32-unknown-unknown`. A diagnostic locates a construct to investigate. Only
the native check below decides whether the rewrite compiles.

Trace who can see each result and who can act, including a viewer without
membership. Check both the handler and the presence of its control. Preserve the
distinction between session drafts, user preferences and space data. Take the
actor, identity and clock from context. Record any original defect you correct
and the behavior that changes.

## Where the source goes

Leave the original and its baselines in place. Write
`patterns/<category>/<name>/main.tsx` (or `main.ts` for logic alone). Use the
original category. Imports may stay in the category or go earlier in
`PATTERN_CATEGORIES` in `tasks/package-layout.ts` — system → product → apps →
examples → showcase → dev. Use explicit relative file extensions and the
authoring declarations in `@commonfabric/pattern-language`.
`base/pattern-language/README.md` covers the types and JSX.

**Stop and take a missing language feature to the owner.** Include the smallest
example, the required behavior and the diagnostic or missing rule in
`docs/specs/compiled-row-runtime/02-pattern-language.md`. Never encode lists or
keys as strings, move pattern behavior into a host, or bypass a check with an
unchecked escape.

## What each check establishes

- **Authoring and plans.** Run `deno task check-row-patterns` from the root. It
  checks TypeScript with the row JSX declarations and invokes the pinned Rust
  compiler. Compilation includes static flow checking and verification of the
  root and linked plans. A flow deferred to runtime still needs a refusal test.
  The task checks a sibling `root.lock` when present.
- **Plain evaluation.** Use `runPlainProbe` in
  `base/pattern-compiler/test/harness/plain-module.ts` with the rewrite's source
  and deterministic viewer, event, row and integrity fixtures.
  `base/pattern-compiler/test/lunch-poll.test.ts` shows the binding. Pass the
  actual rewrite from `patterns/` to `createPatternProgram` in
  `base/pattern-compiler/src/lower/source.ts`. The example loads a survey. For
  individual expressions see `base/pattern-compiler/README.md`. Run the focused
  fixture with
  `deno test -A --frozen --shuffle=$(deno task -q test-seed) <test-file>`. Plain
  evaluation exercises logic. The installed plan decides access.
- **Parity.** Commit a map beside the rewrite covering every original test with
  its counterpart or an explicit decision and reason for dropping it. Run the
  M11.1 harness command in the pattern brief against the entire map. Each
  counterpart must pass on the plan without a browser and through the rendered
  control in a browser. Verify delivery and resulting state, including refusals.
  `runtime/core/server/tests/gesture_delivery.rs` exercises a mounted listener
  in a test DOM. For browser coverage see
  `runtime/row-client/integration/rust-compiled.browser.test.ts`. A missing
  harness or unmapped test leaves parity open. See LIFE-39 through LIFE-44 and
  T-LIFE-9 in `docs/specs/compiled-row-runtime/13-lifecycle-and-migration.md`
  and T-LANG-16 in the language spec.

Before finishing, run `bin/cf test patterns/`, `deno task check-row-patterns`,
`deno task check-host-boundary`, `deno task check-pattern-tiers` and
`deno task check-baselines-append-only`. Report parity per whole pattern.
