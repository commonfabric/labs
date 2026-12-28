/** The plan of the next rehearsal in words. */

import type { Mark, Stretch } from "./schemas.ts";

const DAYS = "Sunday Monday Tuesday Wednesday Thursday Friday Saturday";

/** Today, tomorrow, or the name of the day. */
export function dayName(day: number, today: number): string {
  return day === today
    ? "Today"
    : day === today + 1
    ? "Tomorrow"
    : day > today && day < today + 7
    ? `On ${DAYS.split(" ").at((day + 4) % 7) ?? ""}`
    : day > today
    ? `In ${day - today} days`
    : "At the last rehearsal";
}

function stretch(from: number, to: number): string {
  return from === to ? `${from}` : `${from} to ${to}`;
}

/** Such as "Tomorrow: bars 38 to 51, then 1 to 8." */
export function planned(
  plan: readonly Stretch[],
  day: number,
  today: number,
): string {
  if (plan.length === 0) return "The next rehearsal has no plan yet.";
  let text = "";
  for (const s of plan) {
    text = text === ""
      ? `bars ${stretch(s.from, s.to)}`
      : `${text}, then ${stretch(s.from, s.to)}`;
  }
  return `${dayName(day, today)}: ${text}.`;
}

/** The number of each bar. */
export const EACH =
  "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56";

/** One digit for each bar: how many of the marks are there. */
export function heatOf(marks: readonly Mark[]): string {
  let text = "";
  for (const bar of EACH.split(" ")) {
    text += `${Math.min(9, marks.filter((m) => m.bar === Number(bar)).length)}`;
  }
  return text;
}

/** One digit for each bar: 1 if the plan has it. */
export function plannedBars(plan: readonly Stretch[]): string {
  let text = "";
  for (const bar of EACH.split(" ")) {
    text += plan.some((p) => p.from <= Number(bar) && Number(bar) <= p.to)
      ? "1"
      : "0";
  }
  return text;
}
