import { assert, assertEquals, assertExists, assertNotEquals } from "@std/assert";
import {
  type Arrangements,
  arrangementRules,
  type Labeled,
  fitBoard,
  MIN_BOARD_SCALE,
  tileCopies,
} from "./board-fit.ts";
import {
  BOTTOM_CHART_RULES,
  DASHBOARD_GRID_RULE,
  TILE_BOX_RULE,
  tileContentRules,
} from "./chart-layout.ts";
import { TILE_LAYOUT_FIXTURES } from "./tile-layout-fixtures.ts";
import { SPARKLINE_HEIGHT } from "./tile-render-values.ts";
import { renderTile } from "./tile-render.ts";
import { maxOf, minOf } from "@commonfabric/collections/math";
import { test } from "@commonfabric/test-support/test";

const tiles: readonly Labeled[] = TILE_LAYOUT_FIXTURES;
const fourAcross = Array.from(
  { length: tiles.length / 4 },
  (_, row) => tiles.slice(row * 4, row * 4 + 4),
);
// Four across, a wider one with a row for each of its columns, and a column.
const ARRANGEMENTS: Arrangements<Labeled> = [
  fourAcross,
  fourAcross[0].map((_, column) => fourAcross.map((row) => row[column])),
  tiles.map((tile) => [tile]),
];

/** The fixture tiles' page, in a window of `width` by `height`. */
async function board(
  width: number,
  height: number,
  arrangements = ARRANGEMENTS,
) {
  const copies = tileCopies(arrangements);
  const frame = document.createElement("iframe");
  frame.style.cssText =
    `position:fixed;top:0;left:0;border:0;width:${width}px;height:${height}px`;
  frame.srcdoc = `<!doctype html><style>
    body{margin:0 auto;padding:18px 20px 26px;--surface:#111;font-family:-apple-system,"Segoe UI",Roboto,sans-serif}
    ${DASHBOARD_GRID_RULE}
    ${TILE_BOX_RULE}
    ${BOTTOM_CHART_RULES}
    ${tileContentRules(SPARKLINE_HEIGHT)}
    ${arrangementRules(arrangements)}
  </style><div class="grid" data-arrangement="0">${
    TILE_LAYOUT_FIXTURES.flatMap(({ label, view }) =>
      Array.from(
        { length: copies.get(label) ?? 1 },
        (_, copy) => renderTile(label, view, copy),
      )
    ).join("")
  }</div>`;
  const loaded = new Promise((resolve) => frame.onload = resolve);
  document.body.append(frame);
  await loaded;
  const page = frame.contentDocument;
  const grid = page?.querySelector<HTMLElement>(".grid");
  assertExists(page);
  assertExists(grid);
  const root = page.documentElement;
  return {
    root,
    grid,
    fit: () =>
      fitBoard(page.body, grid, arrangements.length, MIN_BOARD_SCALE),
    /** What the reader sees of the page as it stands. */
    shown: () => {
      const tiles = [...grid.children]
        .filter((tile) => getComputedStyle(tile).display !== "none")
        .map((tile) => tile.getBoundingClientRect());
      return {
        across: new Set(tiles.map(({ left }) => Math.round(left))).size,
        scale: Number(page.body.style.zoom),
        page: page.body.getBoundingClientRect(),
        window: { width: root.clientWidth, height: root.clientHeight },
        tilesEnd: maxOf(tiles.map(({ bottom }) => bottom)),
        scrolls: root.scrollHeight > root.clientHeight &&
          getComputedStyle(root).overflowY !== "hidden",
        shapes: tiles.map(({ width, height }) => height / width),
      };
    },
    remove: () => frame.remove(),
  };
}

/** What the reader sees once the page fits a window of `width` by `height`. */
async function fitted(width: number, height: number) {
  const page = await board(width, height);
  try {
    page.fit();
    return page.shown();
  } finally {
    page.remove();
  }
}

type Fitted = Awaited<ReturnType<typeof fitted>>;

const fillsWidth = ({ page, window }: Fitted) =>
  page.width <= window.width && page.width >= window.width - 2;

const fitsWhole = ({ page, window, tilesEnd, scrolls }: Fitted) =>
  page.right <= window.width && tilesEnd <= window.height && !scrolls;

test("a wide window shows the board whole in the wider arrangement", async () => {
  const shown = await fitted(1700, 750);
  assertEquals(shown.across, 6);
  assert(fitsWhole(shown), "the board fits the window whole");
  assert(shown.scale > 1, `the board is enlarged to fill it: ${shown.scale}`);
});

test("a tall window shows the board whole four across", async () => {
  const shown = await fitted(1100, 1400);
  assertEquals(shown.across, 4);
  assert(fitsWhole(shown), "the board fits the window whole");
  assert(fillsWidth(shown), "four across takes the window's width");
});

test("a window too short for the board scrolls the widest readable arrangement", async () => {
  // Six across, four across and the column are all readable at this width.
  const shown = await fitted(1100, 300);
  assertEquals(shown.across, 6);
  assert(shown.scrolls, "the page scrolls");
  assert(fillsWidth(shown), `six across takes the window's width: ${shown.page.width}`);
  assert(shown.scale >= MIN_BOARD_SCALE);
});

test("a phone's window shows a readable column that scrolls", async () => {
  const shown = await fitted(390, 800);
  assertEquals(shown.across, 1);
  assert(!fitsWhole(shown), "the column is taller than the window");
  assert(shown.scrolls, "the page scrolls");
  assert(fillsWidth(shown), `the column takes the window's width: ${shown.page.width}`);
  assert(shown.scale >= MIN_BOARD_SCALE);
});

test("a window too narrow for a readable tile still fits a column to its width", async () => {
  const shown = await fitted(150, 400);
  assertEquals(shown.across, 1);
  assert(shown.scale < MIN_BOARD_SCALE);
  assert(fillsWidth(shown), `the column takes the window's width: ${shown.page.width}`);
});

// A browser zoomed to 200% gives the page half the room, in the page's own
// pixels, that the same window gives it at 100%, and each of those pixels
// twice the size on the screen.
test("zooming the browser in raises the smallest a tile is shown", async () => {
  const unzoomed = await fitted(1100, 600);
  assert(fitsWhole(unzoomed), "at 100% the board fits the window whole");
  const zoomed = await fitted(550, 300);
  assert(zoomed.scrolls, "at 200% the board scrolls rather than shrink");
  assert(zoomed.scale >= MIN_BOARD_SCALE);
});

test("zooming the browser out lets the board fit whole in a smaller window", async () => {
  const unzoomed = await fitted(700, 380);
  assert(unzoomed.scrolls, "at 100% the board is too small to show whole");
  const zoomed = await fitted(1400, 760);
  assert(fitsWhole(zoomed), "at 50% the board fits the window whole");
});

test("a tile filling several cells shows a copy in each, and only there", async () => {
  // Four across with a row of the placeholder under it, and a column.
  const placeholder = tiles[11];
  assertEquals(placeholder.label, "your metric here");
  const arrangements: Arrangements<Labeled> = [
    [...fourAcross, [placeholder, placeholder, placeholder, placeholder]],
    tiles.map((tile) => [tile]),
  ];
  const shownCopies = async (width: number, height: number) => {
    const page = await board(width, height, arrangements);
    try {
      page.fit();
      return [...page.grid.querySelectorAll<HTMLElement>(
        `[data-tile-label="your metric here"]`,
      )].filter((tile) => getComputedStyle(tile).display !== "none")
        .map((tile) => ({
          top: Math.round(tile.getBoundingClientRect().top),
          inert: tile.inert,
        }));
    } finally {
      page.remove();
    }
  };
  const fourAcrossCopies = await shownCopies(1100, 1400);
  assertEquals(fourAcrossCopies.length, 5);
  assertEquals(new Set(fourAcrossCopies.slice(1).map(({ top }) => top)).size, 1);
  assertEquals(fourAcrossCopies.map(({ inert }) => inert), [
    false,
    true,
    true,
    true,
    true,
  ]);
  assertEquals((await shownCopies(390, 800)).length, 1);
});

test("fitting the page again keeps the reader's place in it", async () => {
  const page = await board(390, 800);
  try {
    page.fit();
    page.root.scrollTop = page.root.scrollHeight / 2;
    const before = page.root.scrollTop;
    assertNotEquals(before, 0);
    page.fit();
    assert(
      Math.abs(page.root.scrollTop - before) <= 1,
      `the page scrolled from ${before} to ${page.root.scrollTop}`,
    );
  } finally {
    page.remove();
  }
});

test("every tile keeps one shape whatever the window", async () => {
  const windows = [[1700, 750], [1100, 1400], [1100, 300], [390, 800]];
  const shapes = (await Promise.all(
    windows.map(([width, height]) => fitted(width, height)),
  )).flatMap(({ shapes }) => shapes);
  for (const shape of shapes) {
    assert(
      Math.abs(shape - shapes[0]) < 0.01,
      `tiles of shapes from ${minOf(shapes)} to ${maxOf(shapes)}`,
    );
  }
});
