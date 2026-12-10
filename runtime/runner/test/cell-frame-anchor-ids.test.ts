/**
 * `frameAnchorIds()`: the id source a cell's write anchors plain array-element
 * objects with, chosen by the frame the cell was made in.
 */

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";
import { makeFrame } from "../src/builder/pattern.ts";
import { frameAnchorIds } from "../src/cell.ts";

describe("frameAnchorIds()", () => {
  it("gives no id source for a cell made under no frame", () => {
    expect(frameAnchorIds(undefined, [{ a: 1 }])).toBeUndefined();
    expect(frameAnchorIds(makeFrame(), [{ a: 1 }])).toBeDefined();
  });

  it("draws ids from the counter of a frame with a cause, outside a builtin's run", () => {
    const frame = makeFrame({ generatedIdCounter: 5, cause: "event" });
    const next = frameAnchorIds(frame, [{ a: 1 }])!;

    expect([next(), next()]).toEqual([5, 6]);
    expect(frame.generatedIdCounter).toBe(7);
  });

  for (
    const [where, props] of [
      ["under a builtin's run", { builtinRun: true, cause: "node" }],
      ["under a frame with no cause", { generatedIdCounter: 5 }],
    ] as const
  ) {
    it(`seeds ids from the write ${where}`, () => {
      const frame = makeFrame(props);
      const counter = frame.generatedIdCounter;
      const ids = (written: unknown) => {
        const next = frameAnchorIds(frame, written)!;
        return [next(), next()];
      };

      const first = ids([{ a: 1 }]);
      expect(first).toEqual(ids([{ a: 1 }]));
      expect(first[0]).not.toEqual(first[1]);
      expect(ids([{ a: 2 }])).not.toContain(first[0]);
      expect(frame.generatedIdCounter).toBe(counter);
    });
  }
});
