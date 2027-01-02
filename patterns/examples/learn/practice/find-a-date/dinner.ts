/** What the page stores, and how the answers are counted. */

import type {
  Default,
  PerSession,
  Principal,
} from "@commonfabric/pattern-language";

import { nameOf, type People, type Person } from "../../people.ts";

export type Can = "yes" | "maybe" | "no";

/** A proposed evening. There is at most one for each day. */
export interface Evening {
  day: number;
  by: Principal;

  /**
   * It was taken off the list. The row and its answers stay, so that they come
   * back when somebody proposes the same day again.
   */
  off?: boolean;
}

/** What one person says about one day. */
export interface Answer {
  day: number;
  by: Principal;
  can: Can;
}

/**
 * The numbers on a calendar. They are stored, because the compiler repeats what
 * is under each entry of a list that is written out in a view, and 31 buttons are
 * too much work for it. It takes what is under a stored row only once.
 */
export interface DayNumber {
  n: number;
}
export type DayNumbers = Default<DayNumber[], [
  { n: 1 },
  { n: 2 },
  { n: 3 },
  { n: 4 },
  { n: 5 },
  { n: 6 },
  { n: 7 },
  { n: 8 },
  { n: 9 },
  { n: 10 },
  { n: 11 },
  { n: 12 },
  { n: 13 },
  { n: 14 },
  { n: 15 },
  { n: 16 },
  { n: 17 },
  { n: 18 },
  { n: 19 },
  { n: 20 },
  { n: 21 },
  { n: 22 },
  { n: 23 },
  { n: 24 },
  { n: 25 },
  { n: 26 },
  { n: 27 },
  { n: 28 },
  { n: 29 },
  { n: 30 },
  { n: 31 },
]>;

export interface State extends People {
  numbers: DayNumbers;

  title: Default<string, "Dinner with friends">;

  /** Time and place, in the words of the host. */
  where: Default<string, "">;

  evenings: Default<Evening[], []>;
  answers: Default<Answer[], []>;

  /** The day that the host has settled. Absent while people still answer. */
  settled?: number;

  /** The month on the calendar of this tab. Absent until somebody turns it. */
  month: PerSession<number | undefined>;
}

export function labelOf(can: Can): string {
  return can === "yes" ? "Yes" : can === "maybe" ? "If need be" : "No";
}

/** The sign on the calendar for the answer of the person who looks at it. */
export function signOf(can: Can | undefined): string {
  if (can === undefined) return "?";
  return can === "yes" ? "✓" : can === "maybe" ? "~" : "✕";
}

/**
 * The days that suit most, or none if nobody can come on any. Everybody who can
 * come counts, also if need be. Between equal days, the one with more plain yeses
 * wins, and then the one with fewer noes.
 */
export function bestDays(
  evenings: readonly Evening[],
  answers: readonly Answer[],
): number[] {
  const counts = new Map<string, number>();
  for (const a of answers) {
    const key = `${a.day} ${a.can}`;
    counts.set(key, (counts.get(key) ?? 0) + 1);
  }
  let most = 1;
  let best: number[] = [];
  for (const { day } of evenings) {
    const yes = counts.get(`${day} yes`) ?? 0;
    const maybe = counts.get(`${day} maybe`) ?? 0;
    const no = counts.get(`${day} no`) ?? 0;
    const points = (yes + maybe) * 1000000 + yes * 1000 - no;
    if (points > most) {
      most = points;
      best = [day];
    } else if (points === most) {
      best.push(day);
    }
  }
  return best;
}

/** What stands under the calendar. */
export function calendarHint(joined: boolean, canWrite: boolean): string {
  if (!canWrite) return "You can look at the answers, but not give one.";
  return joined
    ? "Tap each evening on which you can. A new one goes on the list for everybody."
    : "Join first. Then tap each evening on which you can.";
}

/** The heading of the list, for somebody with this many open evenings. */
export function waitingText(count: number): string {
  if (count === 0) return "You have answered all";
  return count === 1
    ? "1 evening waits for your answer"
    : `${count} evenings wait for your answer`;
}

/** The names of the people with this answer for the day, such as "Ada, Ben". */
export function namesFor(
  people: readonly Person[],
  answers: readonly Answer[],
  day: number,
  can: Can,
): string {
  const these = answers.filter((a) => a.day === day && a.can === can);
  return people.filter((p) => these.some((a) => a.by === p.principal))
    .map((p) => nameOf(p)).join(", ");
}

/** The names of the people who have not answered for the day. */
export function namesWaiting(
  people: readonly Person[],
  answers: readonly Answer[],
  day: number,
): string {
  const these = answers.filter((a) => a.day === day);
  return people.filter((p) => !these.some((a) => a.by === p.principal))
    .map((p) => nameOf(p)).join(", ");
}
