/**
 * Where the moon is in its cycle, and how to draw it.
 *
 * A cycle goes from one new moon to the next. Here every cycle has the same
 * length, which is the mean of the real ones. Real cycles are up to seven hours
 * longer or shorter, and the differences add up before they cancel out. Compared
 * with all new and full moons that NASA lists for 1901 to 2100, a time from this
 * file is wrong by 6.5 hours on average and by 14.5 hours at most. So about one
 * date in four is a day early or late, and none is further off.
 */

const DAY = 86400;

/** 29.530588853 days, in seconds. */
const CYCLE = 2551442.8769;

/** April 8, 2024, 18:21 UTC, when the new moon covered the sun over America. */
const KNOWN_NEW_MOON = 1712600460;

/** The place in the cycle: 0 is a new moon, and 0.5 is a full moon. */
export function phaseAt(time: number): number {
  const cycles = (time - KNOWN_NEW_MOON) / CYCLE;
  return cycles - Math.floor(cycles);
}

/** The first time from `time` on at which the moon is at this place. */
export function nextTime(phase: number, time: number): number {
  const cycles = Math.ceil((time - KNOWN_NEW_MOON) / CYCLE - phase);
  return KNOWN_NEW_MOON + (cycles + phase) * CYCLE;
}

/** The moon counts as full, new or half for a day before and after that time. */
export function phaseName(phase: number): string {
  const days = phase * CYCLE / DAY;
  const quarter = CYCLE / DAY / 4;
  if (days < 1) return "New moon";
  if (days < quarter - 1) return "Waxing crescent";
  if (days < quarter + 1) return "First quarter";
  if (days < 2 * quarter - 1) return "Waxing gibbous";
  if (days < 2 * quarter + 1) return "Full moon";
  if (days < 3 * quarter - 1) return "Waning gibbous";
  if (days < 3 * quarter + 1) return "Last quarter";
  if (days < 4 * quarter - 1) return "Waning crescent";
  return "New moon";
}

/**
 * The cosine of the angle of a phase: 1 at a new moon, -1 at a full moon.
 * Patterns have no `Math.cos`. This formula is 1,400 years old, by Bhaskara,
 * and wrong by less than 0.002.
 */
function cosine(phase: number): number {
  const fromNew = Math.min(phase, 1 - phase) * 2;
  const x = Math.min(fromNew, 1 - fromNew);
  const size = (1 - 4 * x * x) / (1 + x * x);
  return fromNew < 0.5 ? size : -size;
}

/** How much of the side that we see is lit, from 0 to 100. */
export function percentLit(phase: number): number {
  return Math.round(50 - 50 * cosine(phase));
}

/** The form of the lit part: half a circle, and half an ellipse back to the top. */
function litPath(phase: number, x: number, y: number, r: number): string {
  const cos = cosine(phase);
  const waxing = phase < 0.5;
  // The last number of an arc is its direction. The light of a growing moon is
  // on the right, and its ellipse bends to the left once the moon is half full.
  const edge = waxing ? 1 : 0;
  const back = waxing === cos < 0 ? 1 : 0;
  const width = Math.round(Math.abs(cos) * r * 100) / 100;
  return `M${x} ${y - r}A${r} ${r} 0 0 ${edge} ${x} ${
    y + r
  }A${width} ${r} 0 0 ${back} ${x} ${y - r}`;
}

/** South of the equator people see the moon upside down, so its sides change. */
export function bigMoon(phase: number, south: boolean): string {
  return litPath(south ? 1 - phase : phase, 100, 100, 90);
}

/** The dark seas on the big moon, as ellipses in one path. */
export const SEAS =
  "M48 62a24 19 0 0 1 48 0a24 19 0 0 1 -48 0M101 66a15 13 0 0 1 30 0a15 13 0 0 1 -30 0M117 88a17 13 0 0 1 34 0a17 13 0 0 1 -34 0M148 74a8 11 0 0 1 16 0a8 11 0 0 1 -16 0M27 100a17 30 0 0 1 34 0a17 30 0 0 1 -34 0M65 128a15 11 0 0 1 30 0a15 11 0 0 1 -30 0M101 160a5 5 0 0 1 10 0a5 5 0 0 1 -10 0";

/** The day of a time, counted from January 1, 1970, as `utcDay` counts. */
export function dayOf(time: number): number {
  return Math.floor(time / DAY);
}

/** The middle of a day in UTC. The page draws the moon of a day at this time. */
export function noonOf(day: number): number {
  return day * DAY + DAY / 2;
}

function isFullOn(day: number): boolean {
  return dayOf(nextTime(0.5, day * DAY)) === day;
}

/** The dark disks of a month, one for each day. */
export function disks(days: number): string {
  let path = "M0 0";
  for (let i = 0; i < days; i++) {
    path += `M${i * 10 + 1} 5a4 4 0 0 1 8 0a4 4 0 0 1 -8 0`;
  }
  return path;
}

/** The lit parts in a month, of its full moons or of its other days. */
export function litDisks(
  first: number,
  days: number,
  south: boolean,
  full: boolean,
): string {
  let path = "M0 0";
  for (let i = 0; i < days; i++) {
    if (isFullOn(first + i) !== full) continue;
    const phase = phaseAt(noonOf(first + i));
    path += litPath(south ? 1 - phase : phase, i * 10 + 5, 5, 4);
  }
  return path;
}

/** The days of a month with a full moon, such as "22", or "1, 30" for two. */
export function fullDays(first: number, days: number): string {
  let text = "";
  for (let i = 0; i < days; i++) {
    if (isFullOn(first + i)) text += `${text === "" ? "" : ", "}${i + 1}`;
  }
  return text;
}
