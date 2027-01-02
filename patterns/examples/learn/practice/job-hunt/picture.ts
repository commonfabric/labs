/** Draws every application as a path that goes from step to step. */

import { type Application, stepsOf } from "./hunt.ts";

/** The drawing is 400 wide, and each of the four steps has a quarter of it. */
const STEP = 100;
const HEIGHT = 150;

/** The paths are drawn as four shapes, however many applications there are. */
export type Picture = {
  /** How many applications have made each step. A no takes none of them away. */
  counts: number[];
  open: string;
  ended: string;

  /** A dot at the place where each open application is now. */
  dots: string;

  /** The path of the selected application. */
  chosen: string;
  stroke: number;
};

/**
 * Who goes farthest is at the top, and who has ended is below the others at the
 * same step. So a path that ends can turn down without crossing another one.
 */
function groupOf(one: Application): number {
  const ended = one.closed !== undefined && one.yes !== true;
  return 2 * (4 - stepsOf(one)) + (ended ? 1 : 0);
}

export function pictureOf(
  all: readonly Application[],
  selected: Application | undefined,
): Picture {
  const sizes = [0, 0, 0, 0, 0, 0, 0, 0];
  const counts = [0, 0, 0, 0];
  for (const one of all) {
    const group = groupOf(one);
    sizes[group] = (sizes[group] ?? 0) + 1;
    const steps = stepsOf(one);
    for (let i = 0; i < steps; i++) counts[i] = (counts[i] ?? 0) + 1;
  }
  // The next free place in each group, counted from the top.
  const places = [0, 0, 0, 0, 0, 0, 0, 0];
  for (let i = 1; i < 8; i++) {
    places[i] = (places[i - 1] ?? 0) + (sizes[i - 1] ?? 0);
  }
  const gap = Math.min(11, (HEIGHT - 20) / Math.max(1, all.length));
  const open: string[] = ["M0 0"];
  const ended: string[] = ["M0 0"];
  const dots: string[] = ["M0 0"];
  let chosen = "M0 0";
  for (const one of all) {
    const group = groupOf(one);
    const place = places[group] ?? 0;
    places[group] = place + 1;
    const steps = stepsOf(one);
    // At each step, the paths that are left stay together around the middle.
    let y = round(height(place, counts[0] ?? 0, gap));
    let path = `M0 ${y}H${STEP / 2}`;
    for (let i = 1; i < steps; i++) {
      const x = STEP * i;
      const next = round(height(place, counts[i] ?? 0, gap));
      path += `C${x} ${y} ${x} ${next} ${x + STEP / 2} ${next}`;
      y = next;
    }
    const end = STEP * steps - STEP / 2;
    if (group % 2 === 1) {
      path += `C${end + 25} ${y} ${end + 30} ${HEIGHT - 15} ${
        end + 32
      } ${HEIGHT}`;
      ended.push(path);
    } else {
      open.push(path);
      dots.push(`M${end} ${y}h0`);
    }
    if (one === selected) chosen = path;
  }
  return {
    counts,
    open: open.join(""),
    ended: ended.join(""),
    dots: dots.join(""),
    chosen,
    stroke: Math.max(0.5, gap * 0.45),
  };
}

function height(place: number, count: number, gap: number): number {
  return HEIGHT / 2 + (place - (count - 1) / 2) * gap;
}

function round(number: number): number {
  return Math.round(number * 10) / 10;
}

/** The picture in words, for somebody who cannot see it. */
export function pictureText(counts: readonly number[]): string {
  const [found = 0, applied = 0, talked = 0, offer = 0] = counts;
  return `Found ${found}, applied to ${applied}, talked with ${talked}, offers ${offer}.`;
}
