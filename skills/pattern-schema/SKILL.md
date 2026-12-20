---
name: pattern-schema
description: Choose field types, scopes and public views for a compiled pattern.
user-invocable: false
---

# Design a pattern schema

Start at `base/pattern-language/README.md`. Put shared types in `schemas.ts` and
use type imports. For each field identify its writer, readers, default and
expected lifetime. `docs/specs/scoped-cell-instances.md` describes how space,
user and session partitions differ. Read policy is a separate choice.

Verify the empty state, a second actor and a reload. Check the public view and
verb signatures against actual callers. An existing lineage's field IDs live in
its lock. Use `docs/development/cf.md` for previewing a rename or retirement
before saving.
