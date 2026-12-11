import { expect } from "@std/expect";
import {
  type FittedPage,
  fitBoard,
  MIN_BOARD_SCALE,
  type Room,
} from "../board-fit.ts";
import { describe, it } from "@commonfabric/test-support/test";

// The natural size of a page in each of its arrangements: four across, six
// across with a row for each of four across's columns, and a single column.
// `board-fit.browser.test.ts` fits real tiles in a real browser.
const NATURAL = [
  { width: 1100, height: 1000 },
  { width: 1636, height: 700 },
  { width: 296, height: 4000 },
];

/**
 * A page in a window of `width` by `height`. The page measures at its natural
 * size scaled by its zoom, and the window scrolls over it, no further than its
 * end, as a browser's does.
 */
function pageIn(width: number, height: number) {
  const grid: { dataset: { arrangement?: string } } = {
    dataset: { arrangement: "0" },
  };
  const page: FittedPage = {
    style: { zoom: "" },
    getBoundingClientRect() {
      const natural = NATURAL[Number(grid.dataset.arrangement)];
      const zoom = Number(page.style.zoom || 1);
      return { width: natural.width * zoom, height: natural.height * zoom };
    },
    ownerDocument: {
      documentElement: {
        clientWidth: width,
        clientHeight: height,
        get scrollHeight() {
          return Math.max(height, page.getBoundingClientRect().height);
        },
        get scrollTop() {
          return scrollTop;
        },
        set scrollTop(value: number) {
          scrollTop = Math.max(0, Math.min(value, this.scrollHeight - height));
        },
        style: { overflowY: "" },
      } satisfies Room,
    },
  };
  let scrollTop = 0;
  const room = page.ownerDocument.documentElement;
  return {
    room,
    fit: () => fitBoard(page, grid, NATURAL.length, MIN_BOARD_SCALE),
    shown: () => ({
      arrangement: grid.dataset.arrangement,
      scale: Number(page.style.zoom),
      scrolls: room.style.overflowY !== "hidden",
    }),
  };
}

describe("fitBoard()", () => {
  it("shows a wide window the arrangement it fits largest, scaled to fill it", () => {
    const board = pageIn(1700, 750);
    board.fit();
    // Six across fits at 1700/1636, four across at only 750/1000.
    expect(board.shown()).toEqual({
      arrangement: "1",
      scale: 1.039,
      scrolls: false,
    });
  });

  it("shows a tall window four across, scaled to its width", () => {
    const board = pageIn(1100, 1400);
    board.fit();
    expect(board.shown()).toEqual({
      arrangement: "0",
      scale: 1,
      scrolls: false,
    });
  });

  it("scrolls a window too short for the board in the widest readable arrangement", () => {
    // Six across, four across and the column are all readable this wide, but
    // none of them fits whole at a readable scale.
    const board = pageIn(1100, 300);
    board.fit();
    expect(board.shown()).toEqual({
      arrangement: "1",
      scale: 0.672,
      scrolls: true,
    });
  });

  it("fits a window too narrow for a readable tile with the column at its width", () => {
    const board = pageIn(150, 400);
    board.fit();
    expect(board.shown()).toEqual({
      arrangement: "2",
      scale: 0.506,
      scrolls: true,
    });
    expect(board.shown().scale).toBeLessThan(MIN_BOARD_SCALE);
  });

  it("keeps a scrolling reader's place as it fits the page again", () => {
    const board = pageIn(390, 800);
    board.fit();
    expect(board.shown().arrangement).toBe("2");
    board.room.scrollTop = board.room.scrollHeight / 2;
    const place = board.room.scrollTop;
    expect(place).toBeGreaterThan(0);
    board.fit();
    expect(board.room.scrollTop).toBeCloseTo(place);
  });

  it("brings a page shown whole back to its top", () => {
    // Four across, at its natural size, is taller than this window.
    const board = pageIn(1700, 750);
    board.room.scrollTop = 100;
    expect(board.room.scrollTop).toBe(100);
    board.fit();
    expect(board.shown().scrolls).toBe(false);
    expect(board.room.scrollTop).toBe(0);
  });
});
