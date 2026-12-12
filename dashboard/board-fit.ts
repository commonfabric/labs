/**
 * Fits the dashboard's grid of tiles to the window it is shown in.
 *
 * Every tile is laid out at one width, so it keeps one shape wherever it is
 * shown. The registry lays the tiles out in several arrangements, each a
 * different number of tiles across. The page tries each arrangement at its
 * natural size, and shows the one that fits the window at the largest scale,
 * scaled to fit. The whole page scales, header and foot included, as it does
 * when a browser zooms.
 *
 * Some windows hold no arrangement whole at a readable scale, as a phone's
 * does. There the board fits the window's width and scrolls. It takes the
 * widest arrangement still readable at that width, which is a single column on
 * a phone.
 */

/**
 * A layout of the tiles: rows of tiles, all equally
 * long.
 */
export type Arrangement<T> = readonly (readonly T[])[];

/** The arrangements a page can take, of which there is at least one. */
export type Arrangements<T> = readonly [Arrangement<T>, ...Arrangement<T>[]];

/** A tile, as far as arranging it goes. */
export interface Labeled {
  readonly label: string;
}

/** The width of a tile on the dashboard, before the page is scaled. */
export const TILE_WIDTH = 256;

/**
 * The smallest scale the board is shown whole at. A window too small for that
 * scrolls instead.
 */
export const MIN_BOARD_SCALE = 0.6;

/**
 * The styles that let the page take an arrangement: the grid area each copy of
 * each tile stands in, and the areas of each arrangement, which the grid takes
 * by its `data-arrangement` attribute, the arrangement's index in
 * `arrangements`. An arrangement hides the copies it has no cell for.
 * The page is as wide as its grid, so the grid sets the width it is measured
 * at. The window's scroll bar takes the same room whether the page scrolls or
 * not, and the page is never wider than the window once fitted, so fitting it
 * never changes the room it fits in.
 */
export function arrangementRules(arrangements: Arrangements<Labeled>): string {
  const copies = tileCopies(arrangements);
  const labels = [...copies.keys()];
  const counting = (count: number) => Array.from({ length: count }, (_, n) => n);
  const tile = (label: string, copy: number) =>
    `>[data-tile-label=${JSON.stringify(label)}]${
      copy > 0 ? `[data-tile-copy="${copy}"]` : ""
    }`;
  const area = (label: string, copy: number) =>
    `t${labels.indexOf(label)}${copy > 0 ? `-${copy}` : ""}`;
  return [
    `html{scrollbar-gutter:stable;overflow-x:hidden}`,
    `body{width:min-content}`,
    ...labels.flatMap((label) =>
      counting(copies.get(label) ?? 0).map((copy) =>
        `.grid${tile(label, copy)}{grid-area:${area(label, copy)}}`
      )
    ),
    ...arrangements.flatMap((rows, index) => {
      // Each tile's cells, in reading order, hold its copies in turn.
      const placed = new Map<string, number>();
      const areas = rows.map((row) =>
        row.map((cell) => {
          const copy = placed.get(cell.label) ?? 0;
          placed.set(cell.label, copy + 1);
          return area(cell.label, copy);
        }).join(" ")
      );
      const arranged = `.grid[data-arrangement="${index}"]`;
      return [
        `${arranged}{grid-template-areas:"${areas.join(`" "`)}"}`,
        // The copies this arrangement leaves without a cell.
        ...labels.flatMap((label) =>
          counting(copies.get(label) ?? 0).slice(placed.get(label) ?? 0).map(
            (copy) => `${arranged}${tile(label, copy)}{display:none}`,
          )
        ),
      ];
    }),
  ].join("\n");
}

/**
 * How many copies of each tile the page needs: as many as the cells it fills
 * in the arrangement that shows it most often.
 */
export function tileCopies(
  arrangements: Arrangements<Labeled>,
): Map<string, number> {
  const copies = new Map<string, number>();
  for (const rows of arrangements) {
    const cells = new Map<string, number>();
    for (const cell of rows.flat()) {
      const count = (cells.get(cell.label) ?? 0) + 1;
      cells.set(cell.label, count);
      copies.set(cell.label, Math.max(copies.get(cell.label) ?? 0, count));
    }
  }
  return copies;
}

/** The parts of the window's document element that fitting reads and sets. */
export interface Room {
  readonly clientWidth: number;
  readonly clientHeight: number;
  readonly scrollHeight: number;
  scrollTop: number;
  readonly style: { overflowY: string };
}

/** The parts of the page's body that fitting reads and sets. */
export interface FittedPage {
  readonly ownerDocument: { readonly documentElement: Room };
  readonly style: { zoom: string };
  getBoundingClientRect(): { readonly width: number; readonly height: number };
}

/**
 * Puts `grid` in the arrangement that shows `page` largest in its window, and
 * scales `page` to fit. This runs in the browser, when the page loads, when
 * the window changes size, and after every update, which can change how tall
 * a tile is.
 */
export function fitBoard(
  page: FittedPage,
  grid: { readonly dataset: { arrangement?: string } },
  arrangements: number,
  minScale: number,
): void {
  const room = page.ownerDocument.documentElement;
  const { clientWidth, clientHeight } = room;
  // How far down the page the window is scrolled, which measuring loses.
  const scrolled = room.scrollTop / room.scrollHeight;
  page.style.zoom = "1";
  // For each arrangement, the scale that fits the page to the window's width,
  // and the scale that fits all of it in the window.
  const options = Array.from({ length: arrangements }, (_, arrangement) => {
    grid.dataset.arrangement = String(arrangement);
    const { width, height } = page.getBoundingClientRect();
    const across = clientWidth / width;
    return {
      arrangement,
      across,
      whole: Math.min(across, clientHeight / height),
    };
  });
  type Option = typeof options[number];
  const largest = (list: Option[], scale: (option: Option) => number) =>
    list.reduce((a, b) => scale(b) > scale(a) ? b : a);
  const whole = options.filter((option) => option.whole >= minScale);
  const readable = options.filter((option) => option.across >= minScale);
  // Shown whole, the largest. Scrolling, the readable one at the smallest
  // scale, because it is the widest; with none readable, the largest.
  const shown = whole.length > 0
    ? largest(whole, (option) => option.whole)
    : undefined;
  const choice = shown ?? (readable.length > 0
    ? largest(readable, (option) => -option.across)
    : largest(options, (option) => option.across));
  grid.dataset.arrangement = String(choice.arrangement);
  const scale = shown ? shown.whole : choice.across;
  page.style.zoom = String(Math.floor(scale * 1000) / 1000);
  // Text does not scale exactly in proportion, so a page scaled to the window
  // can come out a few pixels taller, which its bottom padding takes. A page
  // shown whole has nothing to scroll.
  room.style.overflowY = shown ? "hidden" : "";
  room.scrollTop = shown ? 0 : scrolled * room.scrollHeight;
}
