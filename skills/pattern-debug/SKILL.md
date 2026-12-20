---
name: pattern-debug
description: Trace a compiled pattern failure through compilation, execution and the browser.
user-invocable: false
---

# Debug a pattern

Use `docs/development/debugging/README.md` to identify the first failing
boundary. Keep the viewer, entry, lock and seed fixed as you reduce the case.
Compare the result of an actor step with the signed client's projection and then
the rendered control. Use `docs/development/cf.md` for reply recovery when a
caller lost the outcome. A repeated invocation can duplicate a write.

For an unexpected refusal, trace the inputs to the decision in
`docs/specs/compiled-row-runtime/08-labels-and-policy.md`. For a missing control
check `runtime/client/src/render/sinks.ts` and the accessible tree as described
in `docs/development/UI_TESTING.md`.
