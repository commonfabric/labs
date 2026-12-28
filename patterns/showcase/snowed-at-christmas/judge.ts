/** Decides what a person may see, and compares memories with the station. */

import { CHRISTMAS, place } from "./calendar.ts";
import type { Kind, Memory } from "./schemas.ts";
import { fits } from "./words.ts";

/**
 * Whether a person may see what the station says about a week, about all
 * Christmases or about all winters. The first three parameters are what that
 * person's own memories opened. See `State`.
 */
export function sees(
  opened: number[],
  christmases: number,
  winters: number,
  kind: Kind,
  start: number,
  week: number,
): boolean {
  if (kind === "winters") return winters > 0;
  if (kind === "christmas") return christmases + winters > 0;
  return seesWeek(opened, christmases, winters, start, week);
}

/** The same for a week. */
export function seesWeek(
  opened: number[],
  christmases: number,
  winters: number,
  start: number,
  week: number,
): boolean {
  const at = place(start, week);
  return at < winters || (week === CHRISTMAS && at < christmases) ||
    opened.includes(at);
}

/**
 * Whether a memory already answers a question, or opens the weeks it is about.
 * Its author must not write about these again.
 */
export function answers(
  memory: Memory,
  kind: Kind,
  start: number,
  week: number,
): boolean {
  if (memory.kind === "winters") {
    return kind !== "week" || place(start, week) < memory.known;
  }
  if (memory.kind === "christmas") {
    return kind === "christmas" ||
      (kind === "week" && week === CHRISTMAS &&
        place(start, week) < memory.known);
  }
  return kind === "week" && memory.start === start && memory.week === week;
}

/** Whether the station agrees with a memory of one week. */
export function agrees(
  memory: Memory,
  temperature: number,
  snow: number,
): boolean {
  return memory.struck || fits(memory.warmth, memory.snow, temperature, snow);
}
