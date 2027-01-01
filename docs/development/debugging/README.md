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
   When the server's read reaches a limit, or the browser reaches one while it
   draws sub-patterns, the page shows the limit's name and value. `rows`,
   `elements` and `value-bytes` bound the data of one read, `fuel` bounds its
   computation, and one page holds at most 256 compiled patterns totaling at
   most 32 MiB. Each different sub-pattern counts as one. Whether a view reaches a limit can
   depend on rows that a viewer may not read, so the server and the browser name
   it only to a viewer who may see all contents of every row the view was given
   ([READ-20](../../specs/compiled-row-runtime/19-interface-and-reads.md)). When
   the page names no limit, test as a viewer who may read all of the view's
   rows. For a page subscribed through the engine queue, adding, changing,
   or removing a row the viewer can read completely can trigger a retry
   after a named limit. Once the server requests a retry, the browser waits
   between one second and one minute and asks again even if nothing else
   changes
   ([CLIENT-25](../../specs/compiled-row-runtime/09-client-and-rendering.md)). A
   failure in the browser for another reason shows only "Core ABI call failed".
