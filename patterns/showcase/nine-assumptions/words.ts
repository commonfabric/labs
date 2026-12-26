/** How the page writes numbers. */

import type { Bench } from "./schemas.ts";

// The page calls these two in many places, and the compiler copies them to each
// one. A conditional costs a lot there, so they have none.

/** For example "7,210", for amounts below a billion. */
function grouped(value: number): string {
  return `${Math.round(Math.abs(value))}`
    .replace(/(\d)(\d{3})$/, "$1,$2")
    .replace(/(\d)(\d{3}),/, "$1,$2,");
}

/** For example "€7,210" or "−€937". */
export function euros(value: number): string {
  const minus = Math.min(1, Math.round(Math.max(0, -value)));
  return `${"−".slice(0, minus)}€${grouped(value)}`;
}

/** How an assumption writes its value. */
export type Scale = Pick<
  Bench,
  "cents" | "before" | "after"
>;

/** For example "40%", "€3.10" or "3,100". */
export function shown(scale: Scale, value: number): string {
  return `${scale.before}${
    scale.cents ? value.toFixed(2) : value < 1000 ? `${value}` : grouped(value)
  }${scale.after}`;
}

/** The same number in other digits, such as "40.0" for "40". */
export function rewritten(value: string): string {
  return value.includes(".") ? `${value}0` : `${value}.0`;
}

/** How much of a difference a fraction of it is, in words. */
export function shareWords(fraction: number): string {
  if (fraction >= 0.95) return "all of the difference";
  if (fraction >= 0.5) return "most of the difference";
  if (fraction >= 0.2) return "a part of the difference";
  return "little of the difference";
}
