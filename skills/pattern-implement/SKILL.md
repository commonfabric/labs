---
name: pattern-implement
description: Build a compiled pattern and compose it with other entries.
user-invocable: false
---

# Implement a pattern

Use `skills/pattern-dev/SKILL.md` and `docs/common/patterns/compiled.md`. The
entry declares state and exposes views and bound handlers. Keep the user's first
observable change small enough to exercise from a second actor. Pass only the
inputs and actions a child needs. Check references and composition against
`base/pattern-language/README.md`.

Write scenarios beside the entry. Use `bin/cf test --root patterns PATH` when
imports cross a directory. Check the category order and verify all plans with
`deno task check-row-patterns`. See `skills/pattern-deploy/SKILL.md` for
installing the result.
