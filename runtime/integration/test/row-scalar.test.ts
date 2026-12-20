/** Checks the browser fixtures' independent CLI reads, writes and subscriptions. */

import { expect } from "@std/expect";

import { Identity } from "@commonfabric/identity";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import { describe, it } from "@commonfabric/test-support/test";

import { ROW_ENGINE } from "../env.ts";
import { acquireRowServer, openRowScalar } from "../row-harness.ts";

describe("row result subscriptions", { ignore: !ROW_ENGINE }, () => {
  for (
    const [example, field, initial, next] of [
      ["counter", "value", 0, 42],
      ["cf-code-editor-cell", "content", "", "Shared plan 🥗"],
    ] as const
  ) {
    it(`observes a committed ${example} write independently of Chrome`, async () => {
      const release = await acquireRowServer();
      try {
        const identity = await Identity.generate({ implementation: "noble" });
        const changed = Promise.withResolvers<unknown>();
        const piece = await openRowScalar(
          identity,
          `examples/${example}/main.tsx`,
          field,
          (value) => {
            if (value !== initial) changed.resolve(value);
          },
        );
        expect(await piece.result.get([field])).toBe(initial);
        await piece.result.set(next, [field]);
        expect(await withStuckNet(changed.promise, "row result update")).toBe(
          next,
        );
        expect(await piece.result.get([field])).toBe(next);
      } finally {
        await release();
      }
    });
  }
});
