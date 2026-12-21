# Debugging a compiled pattern

First identify the failing boundary. Keep the entry, lineage lock, viewer,
address and first failing command with the report. Omit private keys.

1. **Compilation.** Run `deno task check-row-patterns` for pattern types,
   plans, locks and test scenarios. Run `deno task check` for iframe guests
   and shared contracts. Check imports,
   category order and the first diagnostic against the
   [language](../../specs/compiled-row-runtime/02-pattern-language.md).
2. **State.** Reproduce with `bin/cf test PATH --json`. Set `--root` to
   include local imports. Compare the first differing field as the actor
   that observed it. See [test steps](../pattern-tests.md).
3. **Session.** Verify the deployment, selected signer, grants and address.
   Use [read and call](../cf.md#read-and-call) to separate a refused operation
   from an empty projection. For an interrupted call follow
   [reply recovery](../cf.md#recover-a-lost-reply) before repeating a write.
4. **Rendering.** If the view has the expected data, check the template
   and [destination](../../../runtime/client/src/render/sinks.ts). Run
   `deno task integration shell row-shell-browser` for a reload test. Inspect
   [accessible names](../UI_TESTING.md) when a locator misses a control.
