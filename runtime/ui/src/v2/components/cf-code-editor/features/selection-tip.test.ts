// First, so that the document it installs is there when CodeMirror loads.
import "../../../test-utils/dom.ts";

import { expect } from "@std/expect";
import { describe, it } from "@commonfabric/test-support/test";

import { placeSelectionTip, type TipBox } from "./selection-tip.ts";

/** A box from `left` to `right` across and `top` to `bottom` down. */
const box = (
  left: number,
  top: number,
  right: number,
  bottom: number,
): TipBox => ({ left, top, right, bottom });

/** An editor frame 400 wide and 300 tall, 100 down and 50 across the page. */
const FRAME = box(50, 100, 450, 400);

describe("selection-tip", () => {
  describe("placeSelectionTip()", () => {
    it("returns a place 6 below the end of the selection, with its left edge where the selection ends", () => {
      expect(placeSelectionTip(box(140, 180, 150, 200), FRAME, FRAME, 80))
        .toEqual({ top: 106, left: 100 });
    });

    it("returns a left edge 8 inside the frame's right side for a tip that would pass it", () => {
      expect(placeSelectionTip(box(420, 180, 430, 200), FRAME, FRAME, 80))
        .toEqual({ top: 106, left: 312 });
    });

    it("returns a left edge 8 inside the frame's left side for a tip wider than the room beside it", () => {
      expect(placeSelectionTip(box(50, 180, 55, 200), FRAME, FRAME, 600))
        .toEqual({ top: 106, left: 8 });
    });

    it("returns `undefined` for a selection ending above the visible text", () => {
      expect(
        placeSelectionTip(
          box(140, 60, 150, 80),
          FRAME,
          box(50, 100, 450, 400),
          80,
        ),
      ).toBeUndefined();
    });

    it("returns `undefined` for a selection ending below the visible text", () => {
      expect(
        placeSelectionTip(
          box(140, 400, 150, 420),
          FRAME,
          box(50, 100, 450, 400),
          80,
        ),
      ).toBeUndefined();
    });
  });
});
