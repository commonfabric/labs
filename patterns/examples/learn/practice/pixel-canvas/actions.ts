/** What the page stores, and every way to change it. */

import {
  type Default,
  handler,
  type PerSession,
  type Principal,
} from "@commonfabric/pattern-language";

import type { People } from "../../people.ts";
import {
  beside,
  blank,
  changes,
  isBlank,
  LETTERS,
  lineTo,
  painted,
  squareAt,
} from "./picture.ts";
import type { Sheet, Starters } from "./starters.ts";

/** What one person has painted on one sheet. */
interface Share {
  sheet: Sheet;
  by: Principal;
  squares: number;
}

export interface State extends People {
  sheets: Starters;

  /** The sheet that everybody paints on. At first, the oldest one. */
  easel?: Sheet;

  shares: Default<Share[], []>;

  color: PerSession<Default<string, "r">>;

  /** The line that this tab is drawing: its squares, and its sheet. */
  line: PerSession<Default<number[], []>>;
  lineOn: PerSession<Sheet | undefined>;

  /** The square that the arrow buttons have reached. */
  spot: PerSession<number | undefined>;

  /** How many of the newest pictures on the wall this tab has passed over. */
  passed: PerSession<Default<number, 0>>;
}

/**
 * While the pointer moves, only values of this tab change. The browser does
 * that by itself, so the line follows the pointer without waiting.
 */
export const beginLine = handler<
  { sheet: Sheet; x?: number; y?: number },
  State
>(
  ({ sheet, x, y }, s) => {
    if (x === undefined || y === undefined) return;
    s.lineOn = sheet;
    s.line = [squareAt(x, y)];
    s.spot = undefined;
  },
);

export const drawLine = handler<{ x?: number; y?: number }, State>(
  ({ x, y }, s) => {
    const last = s.line.at(-1);
    if (last === undefined || x === undefined || y === undefined) return;
    const next = squareAt(x, y);
    if (next !== last) s.line = [...s.line, ...lineTo(last, next)];
  },
);

export const clearLine = handler<void, State>((_, s) => {
  s.line = [];
});

/**
 * Puts paint on a sheet: on the named squares, or else on those of the line.
 *
 * The event says what to add and not what the picture is afterwards, so two
 * people can paint at the same moment. It goes to the sheet on which the line
 * began, also if somebody has begun a new one since.
 *
 * This handler does not clear the line. A person who paints quickly has begun
 * the next line before the server answers, and would lose it. `clearLine` does
 * that in the tab.
 */
export const paint = handler<
  { color: string; sheet?: Sheet; squares?: number[] },
  State
>((e, s, { issuer }) => {
  const sheet = e.sheet ?? s.lineOn;
  const squares = e.squares ?? s.line;
  if (sheet === undefined || squares.length === 0) return;
  if (e.color.length !== 1 || !LETTERS.includes(e.color)) {
    throw new Error("There is no such color.");
  }
  const after = painted(sheet.pixels, squares, e.color);
  const count = changes(sheet.pixels, after);
  if (count === 0) return;
  sheet.pixels = after;
  const mine = s.shares.find((one) => one.sheet === sheet && one.by === issuer);
  if (mine === undefined) s.shares.push({ sheet, by: issuer, squares: count });
  else mine.squares += count;
});

/**
 * How many sheets there are on one page. In a trial, the server still opened the
 * page with 100 pictures full of small squares, and not with 200. It is better
 * to stop here than to have a page that nobody can open.
 */
export const PAD = 100;

/**
 * The picture on the easel goes to the wall, and nothing is painted over. A
 * second press finds the blank sheet of the first one and adds no other.
 */
export const newSheet = handler<void, State>((_, s) => {
  const empty = s.sheets.find((sheet) => isBlank(sheet.pixels));
  if (empty === undefined && s.sheets.length >= PAD) {
    throw new Error("All sheets are used. Paint on an old one again.");
  }
  if (empty === undefined) s.sheets.push({ pixels: blank() });
  s.easel = empty ?? s.sheets.at(-1);
});

/** Shows older pictures, or newer ones with a number below 0. */
export const walk = handler<{ by: number }, State>(({ by }, s) => {
  s.passed = Math.max(0, s.passed + by);
});

export const putOnEasel = handler<{ sheet: Sheet }, State>(({ sheet }, s) => {
  s.easel = sheet;
  s.passed = 0;
});

export const choose = handler<{ color: string }, State>(({ color }, s) => {
  s.color = color;
});

export const step = handler<{ across: number; down: number }, State>(
  ({ across, down }, s) => {
    // The first press shows the square in the middle.
    s.spot = s.spot === undefined ? 119 : beside(s.spot, across, down);
  },
);
