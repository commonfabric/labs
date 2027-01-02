/** The styles of the page, and the drawing of the stand. */

import { COLUMNS, ROWS } from "./board.ts";

/**
 * The drawing is 76 wide and 88 high, and each cell is 10 wide. The pieces wait
 * above the stand, so the first line of cells begins 14 below the top.
 */
const LEFT = 3;
const TOP = 14;

export const page =
  "display:flex;flex-wrap:wrap;gap:1.5rem;align-items:center;width:100%;max-width:62rem;margin:0 auto;padding:1rem;box-sizing:border-box";
export const quiet =
  "margin:0;color:var(--cf-theme-color-text-muted);font-size:0.875rem";
export const heading = "margin:0;font-size:1rem";
export const row = "display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem";
export const wrap = "min-width:0;overflow-wrap:anywhere";

export const stand =
  "position:relative;width:100%;aspect-ratio:76 / 88;overflow:hidden;user-select:none";
export const cover = "position:absolute;inset:0";

/** Red pieces have a flat rim, and yellow ones a ring. Color is not enough. */
function look(side: string): string {
  return side === "yellow"
    ? "background:#f5bf22;border:0.5rem double #b47a00"
    : "background:#d93a2b;border:0.5rem solid #a92519";
}

/** The place for a piece. An empty cell keeps its piece above the stand. */
export function piece(side: string, cell: number): string {
  const column = cell % COLUMNS;
  const line = Math.floor(cell / COLUMNS);
  const x = (LEFT + column * 10 + 0.5) / 76 * 100;
  const y = (TOP + line * 10 + 0.5) / 88 * 100;
  // A new piece falls, and the further the longer. An emptied cell has no
  // transition, so a cleared board is empty at once.
  const move = side === ""
    ? `opacity:0;transform:translateY(-${(line * 10 + TOP) / 9 * 100}%)`
    : `transform:translateY(0);transition:transform ${0.2 + line * 0.06}s`;
  return `position:absolute;left:${x}%;top:${y}%;width:${9 / 76 * 100}%;` +
    `aspect-ratio:1;box-sizing:border-box;border-radius:50%;${
      look(side)
    };${move}`;
}

/** A small piece beside a name. */
export function chip(side: string): string {
  return `flex:0 0 auto;width:2rem;height:2rem;box-sizing:border-box;border-radius:50%;${
    look(side)
  }`;
}

/** The button over a column. It reaches from the waiting piece to the floor. */
export function slot(column: number, open: boolean): string {
  return `position:absolute;top:0;left:${
    (LEFT + (column - 1) * 10) / 76 * 100
  }%;width:${10 / 76 * 100}%;height:90%;padding:0.25rem 0;display:flex;` +
    `justify-content:center;align-items:flex-start;border:0 solid transparent;` +
    `background:transparent;cursor:${open ? "pointer" : "default"}`;
}

/** The piece that waits above a column. */
export function waiting(side: string): string {
  return `width:60%;aspect-ratio:1;box-sizing:border-box;border-radius:50%;opacity:0.55;${
    look(side)
  }`;
}

/** One half of the score, with a line under the player whose turn it is. */
export function half(active: boolean): string {
  return `flex:1 1 0;min-width:0;display:flex;flex-direction:column;align-items:flex-start;gap:0.5rem;padding:0.75rem;` +
    `border-radius:0.5rem;background-color:var(--cf-theme-color-surface);` +
    `border:2px solid var(--cf-theme-color-${active ? "primary" : "border"})`;
}

function circle(x: number, y: number, r: number): string {
  // Counterclockwise, which cuts a hole into a plate that is drawn clockwise.
  return `M${x - r} ${y}a${r} ${r} 0 1 0 ${2 * r} 0a${r} ${r} 0 1 0 -${
    2 * r
  } 0z`;
}

function middleOf(cell: number): { x: number; y: number } {
  return {
    x: LEFT + cell % COLUMNS * 10 + 5,
    y: TOP + Math.floor(cell / COLUMNS) * 10 + 5,
  };
}

/** The stand with its 42 holes. */
export function plate(): string {
  const parts = ["M3 12h70a3 3 0 0 1 3 3v62h-76v-62a3 3 0 0 1 3 -3z"];
  for (let cell = 0; cell < COLUMNS * ROWS; cell++) {
    const { x, y } = middleOf(cell);
    parts.push(circle(x, y, 4));
  }
  return parts.join("");
}

/** A ring on each of these cells. */
export function rings(cells: readonly number[], r: number): string {
  // The browser refuses an empty path, and "M0 0" draws nothing.
  const parts = ["M0 0"];
  for (const cell of cells) {
    const { x, y } = middleOf(cell);
    parts.push(circle(x, y, r));
  }
  return parts.join("");
}
