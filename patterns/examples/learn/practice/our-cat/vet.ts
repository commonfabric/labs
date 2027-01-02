/** When each vaccination is due. */

import type { Visit } from "./rows.ts";

/** Two people can write the same vaccination as "Rabies" and "rabies ". */
function keyOf(vaccine: string): string {
  return vaccine.trim().toLowerCase();
}

/**
 * Whether this visit says when its vaccination is due. An earlier visit with the
 * same vaccination does not count any more, also if the later one has no date.
 */
export function isDue(visit: Visit, visits: readonly Visit[]): boolean {
  if (visit.next === undefined) return false;
  const key = keyOf(visit.vaccine);
  let latest = visit;
  for (const other of visits) {
    if (keyOf(other.vaccine) === key && other.day >= latest.day) latest = other;
  }
  return latest === visit;
}

/** Days from `today` to `next`. It is below zero if `next` has passed. */
export function daysTo(next: string, today: string): number {
  return Temporal.PlainDate.from(today).until(Temporal.PlainDate.from(next))
    .days;
}

/** Such as "in 5 weeks". */
export function dueText(days: number): string {
  if (days < -1) return `${span(-days)} late`;
  if (days === -1) return "1 day late";
  if (days === 0) return "today";
  return days === 1 ? "tomorrow" : `in ${span(days)}`;
}

function span(days: number): string {
  if (days < 21) return `${days} days`;
  if (days < 80) return `${Math.round(days / 7)} weeks`;
  if (days < 700) return `${Math.round(days / 30.4)} months`;
  return `${Math.round(days / 365)} years`;
}

/** What is due within so many days, such as "Rabies in 5 days", or "". */
export function soon(
  visits: readonly Visit[],
  today: string,
  within: number,
): string {
  return visits
    .filter((v) => isDue(v, visits) && daysTo(v.next ?? "", today) <= within)
    .toSorted((a, b) => (a.next ?? "") < (b.next ?? "") ? -1 : 1)
    .map((v) => `${v.vaccine} ${dueText(daysTo(v.next ?? today, today))}`)
    .join(", ");
}
