/** What the strip and the sky show at a moment. */

import type { Watcher } from "./watch.ts";

/**
 * How many seconds after the start of a passage a moment comes. The passage
 * goes from `from` to `to` in `over` seconds.
 */
export function wait(
  at: number,
  from: number,
  to: number,
  over: number,
): number {
  if (over === 0 || to <= from || at <= from) return 0;
  return Math.round(Math.min(1, (at - from) / (to - from)) * over * 10) / 10;
}

/**
 * A change of opacity that starts after some seconds of a passage. A jump
 * (`over` is 0) shows the new state at once. Otherwise a passage that starts
 * right after a jump would begin with half-faded bars.
 */
export function fade(on: boolean, seconds: number, over: number): string {
  return `opacity:${on ? "1" : "0"};transition:opacity ${
    over === 0 ? "0" : "0.4"
  }s linear ${seconds}s`;
}

/**
 * Where the moon stands, in pixels from the middle of the sun. It needs about
 * 75 minutes to cover it.
 */
export function moonAt(second: number, dark: number, light: number): number {
  const middle = (dark + light) / 2;
  return Math.max(-260, Math.min(260, Math.round((middle - second) / 30)));
}

/**
 * The speed of the shadow between two points of the path, in km/h, from the
 * presses there: the straight line that fits them best. 0 if there are too few.
 */
export function speed(all: Watcher[], first: number, last: number): number {
  const some = all.filter((w) => w.km >= first && w.km <= last);
  const count = some.length;
  if (count < 3) return 0;
  const km = some.reduce((sum, w) => sum + w.km, 0) / count;
  const at = some.reduce((sum, w) => sum + w.dark, 0) / count;
  const both = some.reduce(
    (sum, w) => sum + (w.km - km) * (w.dark - at),
    0,
  );
  const own = some.reduce((sum, w) => sum + (w.dark - at) * (w.dark - at), 0);
  if (own === 0) return 0;
  return Math.round(both / own * 360) * 10;
}

/** Such as "3,950". */
export function thousands(value: number): string {
  const rest = value % 1000;
  if (value < 1000) return `${value}`;
  return `${Math.floor(value / 1000)},${
    rest < 10 ? "00" : rest < 100 ? "0" : ""
  }${rest}`;
}
