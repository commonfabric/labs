---
name: spec-audit
description: Verify compiled pattern documentation against the language, compiler, plan verifier and their tests.
---

# Spec audit for the pattern compiler

Start with `docs/specs/compiled-row-runtime/03-compiler-and-plan.md`. Compare
the authoring declarations in `base/pattern-language/src/`, the compiler in
`runtime/core/compiler/` and the verifier in `runtime/core/verify/`. Trace a
concrete example through compilation and verification. Check both the contracts
and the tests that exercise their boundaries.

## Audit values

- Name the authority direction for every disagreement before deciding which side
  changes.
- Treat source, tests, and emitted output as evidence; another document's claim
  is only a lead.
- Use independent passes to raise confidence, never as a substitute for cited
  evidence.
- Preserve point-in-time records under `docs/history/`; correct live docs or
  implementation according to the task and the authority split.
- Make load-bearing enumerable facts mechanically checkable when practical.
  Historical audit precedents live at `docs/history/cfc-spec-audit.md` and
  `docs/history/cts-docs-audit-2026-07.md`.
