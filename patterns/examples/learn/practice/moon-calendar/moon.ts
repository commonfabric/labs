/**
 * Where the moon is in its cycle, and how to draw it.
 *
 * The moon is new when it stands in the direction of the sun, and full when it
 * stands opposite. Seen from the earth, both would move evenly if their orbits
 * were circles. `phaseAt` starts with that even movement and corrects it with
 * the largest terms from Jean Meeus, "Astronomical Algorithms", second edition,
 * chapters 47 and 48.
 *
 * Compared with the 50 new and full moons that NASA lists for 2026 and 2027, a
 * time from `phaseAt` is at most 16 minutes wrong, and all dates are right. For
 * 1901 to 2100 it is at most 23 minutes. A date can be wrong only if the moon is
 * new or full that close to midnight, as with 15 of 4,948 in these years.
 */

const DAY = 86400;

/** The mean length of a cycle, 29.5305889 days, in seconds. */
const CYCLE = 2551442.88;

/** January 6, 2000, 14:21 UTC: a new moon, if both moved evenly. */
const EVEN_NEW_MOON = 947168438;

/**
 * The sine of an angle in degrees. Patterns have no `Math.sin`, because its last
 * digits differ between computers. Every angle has the sine of one from -90 to
 * 90 degrees, and there a short polynomial is wrong by less than 0.0002.
 */
function sine(degrees: number): number {
  const turns = degrees / 360 - Math.round(degrees / 360);
  const near = Math.abs(turns) > 0.25 ? Math.sign(turns) * 0.5 - turns : turns;
  const x = near * 6.283185307;
  const xx = x * x;
  return x * (1 - xx / 6 * (1 - xx / 20 * (1 - xx / 42)));
}

/** The place in the cycle: 0 is a new moon, and 0.5 is a full moon. */
export function phaseAt(time: number): number {
  // Centuries from noon on January 1, 2000.
  const t = (time - 946728000) / (36525 * DAY);
  // Three angles in degrees that grow evenly: from the sun to the moon, and how
  // far the sun and the moon are from the places where they come closest.
  const apart = 297.8501921 + 445267.1114034 * t;
  const sun = 357.5291092 + 35999.0502909 * t;
  const moon = 134.9633964 + 477198.8675055 * t;
  // How far the moon is from the place where it crosses the path of the sun.
  const node = 93.272095 + 483202.0175233 * t;
  const degrees = apart +
    6.289 * sine(moon) -
    2.1 * sine(sun) +
    1.274 * sine(2 * apart - moon) +
    0.658 * sine(2 * apart) +
    0.214 * sine(2 * moon) -
    0.114 * sine(2 * node) +
    0.059 * sine(2 * apart - 2 * moon) +
    0.057 * sine(2 * apart - sun - moon);
  const cycles = degrees / 360;
  return cycles - Math.floor(cycles);
}

/** The moon counts as full, new or half for a day before and after that time. */
export function phaseName(phase: number): string {
  const day = 1 / 29.53;
  if (phase < day || phase >= 1 - day) return "New moon";
  if (phase < 0.25 - day) return "Waxing crescent";
  if (phase < 0.25 + day) return "First quarter";
  if (phase < 0.5 - day) return "Waxing gibbous";
  if (phase < 0.5 + day) return "Full moon";
  if (phase < 0.75 - day) return "Waning gibbous";
  if (phase < 0.75 + day) return "Last quarter";
  return "Waning crescent";
}

/** How much of the side that we see is lit, from 0 to 100. */
export function percentLit(phase: number): number {
  return Math.round(50 - 50 * sine(phase * 360 + 90));
}

/**
 * The form of the lit part: half a circle, and half an ellipse back to the top.
 * Every moon here has the radius 4 and its center at `x` and 5.
 */
function litPath(phase: number, x: number): string {
  // From 1 at a new moon through 0 at a half moon to -1 at a full moon. The
  // polynomial is a cosine with an error of 0.02, which a drawing does not show.
  const even = 4 * Math.abs(phase - 0.5) - 1;
  const cos = even * (1.5 - 0.5 * even * even);
  const width = Math.round(Math.abs(cos) * 400) / 100;
  // The 0 or 1 before the end of an arc is its direction. The light of a growing
  // moon is on the right, and its ellipse bends to the left once the moon is half
  // full.
  const edge = phase < 0.5 ? 1 : 0;
  const back = phase < 0.5 === cos < 0 ? 1 : 0;
  return `M${x} 1a4 4 0 0 ${edge} 0 8a${width} 4 0 0 ${back} 0 -8`;
}

/** South of the equator people see the moon upside down, so its sides change. */
export function bigMoon(phase: number, south: boolean): string {
  return litPath(south ? 1 - phase : phase, 5);
}

/** The dark seas on the big moon, as ellipses in one path. */
export const SEAS =
  "M2.69 3.31a1.07 0.84 0 0 1 2.13 0a1.07 0.84 0 0 1 -2.13 0M5.04 3.49a0.67 0.58 0 0 1 1.33 0a0.67 0.58 0 0 1 -1.33 0M5.76 4.47a0.76 0.58 0 0 1 1.51 0a0.76 0.58 0 0 1 -1.51 0M7.13 3.84a0.36 0.49 0 0 1 0.71 0a0.36 0.49 0 0 1 -0.71 0M1.76 5a0.76 1.33 0 0 1 1.51 0a0.76 1.33 0 0 1 -1.51 0M3.44 6.24a0.67 0.49 0 0 1 1.33 0a0.67 0.49 0 0 1 -1.33 0M5.04 7.67a0.22 0.22 0 0 1 0.44 0a0.22 0.22 0 0 1 -0.44 0";

/** The day of a time, counted from January 1, 1970, as `utcDay` counts. */
export function dayOf(time: number): number {
  return Math.floor(time / DAY);
}

/** The middle of a day in UTC. The page draws the moon of a day at this time. */
export function noonOf(day: number): number {
  return day * DAY + DAY / 2;
}

/** How far the moon is past a phase, from -0.5 to 0.5 of a cycle. */
function past(phase: number, time: number): number {
  const difference = phaseAt(time) - phase;
  return difference - Math.round(difference);
}

/** When the moon would reach a phase if it moved evenly. */
function evenTime(phase: number, cycle: number): number {
  return EVEN_NEW_MOON + (cycle + phase) * CYCLE;
}

/**
 * The day on which the moon reaches a phase in the cycle with this number. The
 * time of an even movement is up to 14 hours wrong, and one correction leaves
 * less than 2 hours. So the day begins or ends at the midnight that is closest,
 * and the phase at that midnight decides between the two.
 */
function dayOfPhase(phase: number, cycle: number): number {
  const even = evenTime(phase, cycle);
  const midnight = Math.round((even - past(phase, even) * CYCLE) / DAY);
  return past(phase, midnight * DAY) < 0 ? midnight : midnight - 1;
}

/** The first cycle that can reach a phase on this day, or later. */
function cycleFrom(phase: number, day: number): number {
  return Math.ceil(((day - 1) * DAY - EVEN_NEW_MOON) / CYCLE - phase);
}

/** The first day from `today` on at which the moon reaches this phase. */
export function nextDay(phase: number, today: number): number {
  const cycle = cycleFrom(phase, today);
  const day = dayOfPhase(phase, cycle);
  return day < today ? dayOfPhase(phase, cycle + 1) : day;
}

/** A disk for each day on the poster, where a day is 10 wide and 10 high. */
function disk(i: number): string {
  return `M${i * 10 + 1} 5a4 4 0 0 1 8 0a4 4 0 0 1 -8 0`;
}

/** The dark disks of a month. */
export function disks(days: number): string {
  let path = "";
  for (let i = 0; i < days; i++) path += disk(i);
  return path;
}

/** The lit parts of these disks. */
export function litParts(first: number, days: number, south: boolean): string {
  let path = "";
  for (let i = 0; i < days; i++) {
    // In a drawing of this size nobody sees the error of the even movement, and
    // `phaseAt` for each day of a year is more work than a page may do.
    const cycles = (noonOf(first + i) - EVEN_NEW_MOON) / CYCLE;
    const phase = cycles - Math.floor(cycles);
    path += litPath(south ? 1 - phase : phase, i * 10 + 5);
  }
  return path;
}

/** The full moons of a month: their days, and disks to draw over the others. */
export function fullMoons(
  first: number,
  days: number,
): { days: string; path: string } {
  let text = "";
  // A path has to begin with M, also if it draws nothing.
  let path = "M0 0";
  let cycle = cycleFrom(0.5, first);
  while (evenTime(0.5, cycle) < (first + days + 1) * DAY) {
    const i = dayOfPhase(0.5, cycle) - first;
    if (i >= 0 && i < days) {
      // Some months have two full moons, such as "1, 31".
      text += `${text === "" ? "" : ", "}${i + 1}`;
      path += disk(i);
    }
    cycle++;
  }
  return { days: text, path };
}
