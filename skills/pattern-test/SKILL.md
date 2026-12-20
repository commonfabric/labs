---
name: pattern-test
description: Write and run native tests for compiled Common Fabric patterns.
user-invocable: false
---

# Pattern tests

Read `docs/development/pattern-tests.md` for the language, available assertions,
and diagnostic format. Keep `.test.ts` or `.test.tsx` files beside the pattern.
Cover what each participant can do, what they can observe after a change, and
what must be refused.

Run `bin/cf test patterns/` from the repository root, or pass the test file or
its parent directory. The command finds nested tests in path order. Reproduce a
failure with `--seed N`. Use `--json` for a machine-readable report. Check
authoring types and locked entries with `deno task check-row-patterns`.

For interaction through a browser see
`skills/pattern-test-to-integration/SKILL.md`.
