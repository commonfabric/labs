/** Where things are on the chart, as CSS. */

import { expected, type Outlook, reach } from "./sum.ts";
import { euros } from "./words.ts";

/** What the bottom of the chart stands for, and its height, in euros. */
export type Axis = { floor: number; span: number };

/** How far up an amount is, in percent of the chart. */
export function up(axis: Axis, amount: number): number {
  return Math.round((6 + (amount - axis.floor) / axis.span * 88) * 100) / 100;
}

/** How long an amount is, in percent of the chart. */
export function long(axis: Axis, amount: number): number {
  return Math.round(amount / axis.span * 8800) / 100;
}

// The page describes the chart with CSS custom properties, so that a tab can
// move it without asking the server. Each name ends with the version of the
// forecast. The page sets all of them for the forecast in use. A tab that tries
// something sets them again further inside. Once somebody changes the forecast,
// the names of that trial are no longer read, and so it ends.

/**
 * Sets `--b1` to `--b12` and `--h1` to `--h12`, the bottom and the height of
 * each week's loaf.
 */
export function loaves(outlook: Outlook, axis: Axis, version: number): string {
  return [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((w) => {
    const middle = expected(outlook, w);
    const half = middle * reach(outlook, w);
    return `--b${w}v${version}:${up(axis, middle - half)}%;--h${w}v${version}:${
      long(axis, 2 * half)
    }%;`;
  }).join("");
}

/** Closes the slider of each card. The ninth, the wages, has none. */
export function closed(version: number): string {
  return [1, 2, 3, 4, 5, 6, 7, 8].map((slot) =>
    `--o${slot}v${version}:none;--c${slot}v${version}:flex;`
  ).join("");
}

/** Lets everything further inside use the names without the version. */
export function current(version: number): string {
  const weeks = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((w) =>
    `--b${w}v${version}:inherit;--b${w}:var(--b${w}v${version});--h${w}v${version}:inherit;--h${w}:var(--h${w}v${version});`
  ).join("");
  const cards = [1, 2, 3, 4, 5, 6, 7, 8].map((slot) =>
    `--o${slot}v${version}:inherit;--o${slot}:var(--o${slot}v${version});--c${slot}v${version}:inherit;--c${slot}:var(--c${slot}v${version});`
  ).join("");
  const rest = ["n", "calm", "try", "seen", "old"].map((name) =>
    `--${name}v${version}:inherit;--${name}:var(--${name}v${version});`
  ).join("");
  return `${weeks}${cards}${rest}`;
}

/** Marks one week and shows what the page says about it. */
export function marked(week: number): string {
  return [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12].map((w) =>
    w === week
      ? `--m${w}:#dfe9e1;--r${w}:block;`
      : `--m${w}:transparent;--r${w}:none;`
  ).join("");
}

/** What the page says about a week. */
export function reading(
  week: number,
  dates: string,
  total: number,
  days: number,
  low: number,
  high: number,
): string {
  const off = total < low
    ? `, ${euros(low - total)} less than that`
    : total > high
    ? `, ${euros(total - high)} more than that`
    : "";
  const till = days >= 7
    ? ` The till says ${euros(total)}${off}.`
    : days > 0
    ? ` ${euros(total)} in the first ${days} days.`
    : "";
  return `Week ${week}, ${dates}. Expected ${euros(low)} to ${
    euros(high)
  }.${till}`;
}
