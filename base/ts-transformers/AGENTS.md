# @commonfabric/ts-transformers — Agent Guide

TypeScript AST transformer pipeline that compiles the CTS dialect (natural
TS/JSX pattern source) into explicit, schema-annotated reactive form for the
Common Fabric runtime. 27 ordered stages (`CFC_TRANSFORMER_STAGES`,
`src/cf-pipeline.ts`): validation → JSX routing → lift/closure lowering → schema
injection → builder hoisting + `__cfReg` registration → schema generation →
module-scope hardening.

## Where answers live

| Question                                                   | Read                                                                                                                   |
| ---------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------- |
| Pattern language and lowering for the compiled row runtime | `docs/specs/compiled-row-runtime/02-pattern-language.md` and `docs/specs/compiled-row-runtime/03-compiler-and-plan.md` |
| CTS pipeline stages and their order                        | `base/ts-transformers/src/cf-pipeline.ts`                                                                              |
| CTS contracts and implementation at cutover                | `docs/history/specs/ts-transformer/README.md`                                                                          |
| Human-narrative intro to the whole compile story           | `docs/tutorial/07-compilation.md`                                                                                      |
| How types become schemas                                   | `base/schema-generator/AGENTS.md` and the `JSONSchema` type in `base/api/index.ts`                                     |
| Add a type-arg→schema lowering (e.g. `sqliteQuery<Row>`)   | `docs/adding-type-arg-schema-lowering.md`                                                                              |
| Array-method callback internals                            | `docs/array-method-callback-pipeline.md`                                                                               |
| Fixture test workflow                                      | `test/fixtures/README.md`                                                                                              |
| Unit-test harnesses + assertion helpers                    | `test/README.md`                                                                                                       |
| Investigation probes (not tests)                           | `test/diagnostics/README.md`                                                                                           |

## Instruments

- See what the transformer emits (always do this before inferring from source):
  `deno task cf check <pattern-or-fixture>.tsx --show-transformed --no-run` —
  pipe through `| deno task cf view` for a syntax-aware pager.
- Run one fixture: `env FIXTURE=<name> deno task test`. Regenerate goldens:
  `UPDATE_GOLDENS=1` (runner in `base/test-support`). Fixture suites live under
  `test/fixtures/<suite>/` as `*.input.tsx` / `*.expected.jsx` pairs;
  `closures/` is by far the largest.
- Population-scale questions ("how often does the analyzer say X across
  fixtures?") → write/revive a probe, `test/diagnostics/README.md`.

## Local facts that will bite you

- Bare `node.getText()` throws on synthetic nodes; the repo lint rule
  `lint-plugins/no-node-get-text.ts` forbids it in src. Use `getNodeText()` /
  `getExpressionText()` (`src/ast/utils.ts`).
- Stage order is behavior (invariant C-002). Notably BuilderCallHoisting runs
  AFTER SchemaInjection so hoists are schema-transparent; hoisted consts flush
  before their owning statement for TDZ reasons (spec §11).
- Cross-stage communication goes through `CrossStageState` only
  (`src/core/cross-stage-state.ts`); `typeRegistry` + `schemaHints` are bare
  WeakMaps because schema-generator (separate package) reads them; the
  `schemaInjected` marker deliberately has NO `getOriginalNode` fallback.
- Call detection is provenance-first via `COMMONFABRIC_RUNTIME_EXPORT_REGISTRY`
  (`src/core/commonfabric-runtime-registry.ts`); a guard test asserts it covers
  every callable the runner's builder factory injects. New runtime export ⇒ add
  a registry entry and decide `reactiveOrigin` explicitly.
- Write visitors with `visitEachChildWithJsx` (`src/ast/utils.ts`), not raw
  `ts.visitEachChild` — the stock visitor skips `JsxExpression.expression`, so a
  raw visitor silently misses JSX subtrees.
- The module-scope stages' emitted shapes (`__cf_data` wrapping, hardening
  helpers, the single trailing `__cfReg`) are pattern-matched by the runner's
  sandbox verifier (`@commonfabric/pattern-contract/sandbox-contract`). Changing
  what they emit is a cross-package contract change — module loading breaks
  until the verifier agrees.
- Emitted synthetic identifiers use the `__cf` prefix (`__cfLift_1`,
  `__cf_pattern_input`); `__`-prefixed params are skipped by shrink validation.
  (`__ct*`-prefixed names you'll see in `base/api` type brands are a separate,
  older convention — don't unify without a decision.)
- Terminology: CTS = the TypeScript dialect this package compiles (glossary:
  "Common Fabric TypeScript"). CFC = Contextual Flow Control, the
  information-flow security model (`specs` repo `cfc/`). The pipeline constant
  prefix `CFC_TRANSFORMER_*` predates this split — it names the CTS pipeline.

## When you change behavior

Update the affected fixtures and live package guidance together.
`test/spec-sync.test.ts` compares the CTS stages with the list at cutover. A
change to the pipeline order also needs a review of that test's baseline.
