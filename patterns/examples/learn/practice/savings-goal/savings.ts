/** Money in whole cents, the forecast, and the picture of both. */

import { longDate } from "./dates.ts";

/** One payment. The day counts from January 1, 1970, as `utcDay` does. */
type Step = {
  day: number;

  /** Above zero for money put in, and below zero for money taken out. */
  cents: number;
};

/** Reads "40", "12.5" or "12,50" as cents. Other texts give `undefined`. */
export function readCents(text: string): number | undefined {
  const parts = text.replace("€", "").trim().match(/^(\d+)(?:[.,](\d\d?))?$/);
  if (parts === null) return undefined;
  const cents = Number(parts[1]) * 100 +
    Number((parts[2] ?? "").padEnd(2, "0"));
  return cents > 0 && cents <= 999999999 ? cents : undefined;
}

/** Such as "1200.00", which `readCents` can read again. */
export function plain(cents: number): string {
  return `${Math.floor(cents / 100)}.${`${cents % 100}`.padStart(2, "0")}`;
}

/** Such as "€1,200.00". */
export function money(cents: number): string {
  const text = plain(Math.abs(cents));
  let euros = text.slice(0, -3);
  for (let at = euros.length - 3; at > 0; at -= 3) {
    euros = `${euros.slice(0, at)},${euros.slice(at)}`;
  }
  return `${cents < 0 ? "−" : ""}€${euros}${text.slice(-3)}`;
}

export function sum(steps: readonly { cents: number }[]): number {
  let cents = 0;
  for (const step of steps) cents += step.cents;
  return cents;
}

/** When the goal is reached. Only two of the cases have a day. */
export type Forecast =
  | { kind: "reached"; day: number }
  | { kind: "expected"; day: number; monthly: number }
  | { kind: "too early" }
  | { kind: "not in sight" };

/**
 * Goes on at the pace so far. The money of the first day is what the person
 * began with, so the pace is what came after it, divided by all days since then.
 * Money taken out counts twice: more is missing, and the pace is lower.
 *
 * `steps` are in the order of their days.
 */
export function forecast(
  steps: Step[],
  goal: number,
  today: number,
): Forecast {
  const first = steps[0]?.day ?? today;
  let balance = 0;
  let start = 0;
  let reached = first;
  for (const { day, cents } of steps) {
    if (balance < goal) reached = day;
    balance += cents;
    if (day === first) start = balance;
  }
  if (balance >= goal) return { kind: "reached", day: reached };
  const days = today - first;
  // A pace from less than a week would change too much every day.
  if (days < 7) return { kind: "too early" };
  const gained = balance - start;
  if (gained <= 0) return { kind: "not in sight" };
  const left = Math.ceil((goal - balance) * days / gained);
  if (left > 36500) return { kind: "not in sight" };
  // A month is the twelfth part of 365 days here.
  const monthly = Math.round(gained * 365 / 12 / days);
  return { kind: "expected", day: today + left, monthly };
}

export function headline(result: Forecast): string {
  switch (result.kind) {
    case "reached":
      return `Reached on ${longDate(result.day)}`;
    case "expected":
      return `Reached by ${longDate(result.day)}`;
    case "too early":
      return "When will it be enough?";
    case "not in sight":
      return "Not in sight yet";
  }
}

export function explain(result: Forecast): string {
  switch (result.kind) {
    case "reached":
      return "You have it all together.";
    case "expected":
      return `if it goes on with ${money(result.monthly)} a month`;
    case "too early":
      return "The day appears here one week after the first money.";
    case "not in sight":
      return "Since the first day, too little has been added.";
  }
}

/** What a new page shows, as if somebody had begun 120 days ago. */
export function exampleSteps(today: number): Step[] {
  return [
    { day: today - 120, cents: 25000 },
    { day: today - 92, cents: 12000 },
    { day: today - 61, cents: 12000 },
    { day: today - 45, cents: -6000 },
    { day: today - 31, cents: 12000 },
    { day: today - 12, cents: 9000 },
  ];
}

/** The days and the amount at the edges of the picture. */
export type Frame = {
  from: number;
  to: number;
  top: number;
};

/** The picture is 480 wide and 240 high, with room for the flag at the top. */
export function across(day: number, { from, to }: Frame): number {
  return Math.round(8 + 448 * (day - from) / Math.max(1, to - from));
}

export function up(cents: number, { top }: Frame): number {
  return Math.round(236 - 196 * cents / top);
}

/** The balance from the first day until today, as steps. */
export function balanceLine(
  steps: Step[],
  today: number,
  frame: Frame,
): string {
  let balance = 0;
  let path = `M8 ${up(0, frame)}`;
  for (const { day, cents } of steps) {
    balance += cents;
    path += `H${across(day, frame)}V${up(balance, frame)}`;
  }
  return `${path}H${across(today, frame)}`;
}

/** Dots from one day and amount to another. Each dot is a line of length 0. */
export function dottedLine(
  fromDay: number,
  fromCents: number,
  toDay: number,
  toCents: number,
  frame: Frame,
): string {
  const x = across(fromDay, frame);
  const y = up(fromCents, frame);
  const wide = across(toDay, frame) - x;
  const high = up(toCents, frame) - y;
  const dots = Math.max(1, Math.round(Math.hypot(wide, high) / 10));
  let path = `M${x} ${y}h0`;
  for (let i = 1; i <= dots; i++) {
    path += `M${x + wide * i / dots} ${y + high * i / dots}h0`;
  }
  return path;
}
