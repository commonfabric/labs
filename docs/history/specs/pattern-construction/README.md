---
status: historical
created: 2026-07-28
archived: 2026-12-14
reason: "Superseded by the compiled row runtime at cutover."
superseded-by: docs/specs/compiled-row-runtime/02-pattern-language.md
---

# Pattern construction specs

These documents define how authored patterns become deterministic, serializable
graphs and how builder-produced cells acquire stable identities.

## Document map

- [Pattern graph unification](overview.md) defines the common pattern-builder
  model.
- [First-class serializable factories](node-factory-shipping.md) defines the
  durable factory representation for patterns, modules, and handlers.
- [Cause derivation](cause-derivation.md) defines deterministic causes for
  cells created by builder helpers.
- [Graph snapshot schema](graph-snapshot.md) describes the deferred graph
  metadata format.
- [Rollout plan](rollout-plan.md) records the implementation sequence for the
  graph-unification work.
