---
name: pattern-dev
description: Develop, check and test compiled Common Fabric patterns in TypeScript and TSX.
---

# Developing a pattern

Read `patterns/README.md`, `base/pattern-language/README.md` and
`docs/specs/compiled-row-runtime/02-pattern-language.md`. Use the declarations
in `@commonfabric/pattern-language`. Start with a small example such as
`patterns/examples/counter/main.tsx`. For a port, use
`skills/pattern-rewrite/SKILL.md` and keep `patterns-legacy/` read-only.

Choose a category in `tasks/package-layout.ts`. Keep imports within it or an
earlier category. Define the state each actor can read, the operations they can
invoke, and which updates must persist. Exercise those boundaries with tests
alongside the entry. `docs/development/pattern-tests.md` covers the test
language and ways to inspect failures.

Run `deno task check-row-patterns` to check authoring types, compile entries and
verify plans and locks. Run `bin/cf test patterns/` or select the changed
directory. For UI changes, exercise the delivered controls in a browser,
including a reload and any relevant second viewer. See `skills/cf/SKILL.md` for
local setup and `skills/pattern-deploy/SKILL.md` for installation.
