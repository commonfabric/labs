/** The use between readings, its picture, the comparison and the next bill. */

import { dateOf, dayNumber, shortDate } from "./dates.ts";
import { grouped, type Kind, type Point } from "./meter.ts";

/** What was used between two readings, in thousandths of a unit. */
export type Span = { from: number; to: number; use: number };

/**
 * 52 weeks. A day is compared with the same day of the week a year before,
 * because a home uses more on a Sunday than on a Monday.
 */
export const YEAR = 364;

/**
 * The time between each reading and the next one. `points` are in the order of
 * their days. A span is left out if nobody knows where the old meter ended.
 */
export function spansOf(points: readonly Point[]): Span[] {
  const spans: Span[] = [];
  for (let i = 1; i < points.length; i++) {
    const before = points[i - 1];
    const point = points[i];
    if (before === undefined || point === undefined) continue;
    const end = point.isNew === true ? point.oldEnd : point.value;
    if (end === undefined) continue;
    const use = end - before.value + (point.isNew === true ? point.value : 0);
    spans.push({ from: before.day, to: point.day, use });
  }
  return spans;
}

/** What is known about some days: the use, and on how many of the days. */
type Total = { use: number; days: number };

/** A span that lies only partly in these days counts for that part. */
export function total(
  spans: readonly Span[],
  from: number,
  to: number,
): Total {
  let use = 0;
  let days = 0;
  for (const span of spans) {
    const shared = Math.min(to, span.to) - Math.max(from, span.from);
    if (shared <= 0) continue;
    use += span.use * shared / (span.to - span.from);
    days += shared;
  }
  return { use, days };
}

/** The use of a day in the year before this day, or `undefined`. */
export function usualPerDay(
  points: readonly Point[],
  day: number,
): number | undefined {
  const { use, days } = total(spansOf(points), day - YEAR, day);
  return days === 0 ? undefined : use / days;
}

/** Such as "9.8 kWh". A thousandth of a cubic meter is a liter. */
export function daily(rate: number, kind: Kind): string {
  switch (kind) {
    case "Electricity":
      return `${(rate / 1000).toFixed(1)} kWh`;
    case "Gas":
      return `${(rate / 1000).toFixed(1)} m³`;
    case "Water":
      return `${grouped(Math.round(rate))} liters`;
  }
}

/** Some weeks beside the same weeks a year before. */
export type Comparison = {
  from: number;
  rate: number;

  /**
   * Absent if less than half of those weeks is known. The average of a whole
   * year does not count, because a home needs more gas in winter.
   */
  before?: number;
};

/** The time since the reading before the last one, but at least four weeks. */
export function compare(spans: readonly Span[]): Comparison | undefined {
  const last = spans.at(-1);
  if (last === undefined) return undefined;
  const from = Math.min(last.from, last.to - 28);
  const now = total(spans, from, last.to);
  const weeks = last.to - from;
  // More than a year after the reading before, last year has some of the same
  // days. They are left out too.
  const near = spans.filter((span) =>
    span.to <= from && span.to - span.from <= 2 * weeks
  );
  const then = total(near, from - YEAR, last.to - YEAR);
  return {
    from: Math.max(from, spans[0]?.from ?? from),
    rate: now.use / now.days,
    before: 2 * then.days < weeks ? undefined : then.use / then.days,
  };
}

export function headline(weeks: Comparison | undefined, kind: Kind): string {
  return weeks === undefined
    ? "no use yet"
    : `${daily(weeks.rate, kind)} a day`;
}

/** Such as "12% less than in the same weeks last year". */
export function inPercent(rate: number, before: number | undefined): string {
  if (before === undefined) {
    return "The same weeks last year are not known yet.";
  }
  if (before === 0) return "Nothing was used in the same weeks last year.";
  const percent = Math.round(100 * (rate - before) / before);
  if (percent === 0) return "As much as in the same weeks last year.";
  const word = percent < 0 ? "less" : "more";
  return `${Math.abs(percent)}% ${word} than in the same weeks last year.`;
}

/** The next bill. The use is in thousandths, the cost in hundredths of a cent. */
export type Bill = {
  from: number;
  to: number;
  cost: number;

  /** The use that is read already, expected from last year, and guessed. */
  read: number;
  lastYear: number;
  guessed: number;
};

/**
 * Adds up the days of the bill. Until the last reading, it takes the use that was
 * read. Each later day counts like the same day a year before, so a winter that
 * is still to come counts as a winter if there are readings from the last one. A
 * day about which nothing is known counts as the average of the last year.
 */
export function billOf(
  points: readonly Point[],
  terms: { billed: string; months: number; price: number; fee: number },
  today: number,
): Bill | undefined {
  const spans = spansOf(points);
  const last = points.at(-1)?.day ?? 0;
  const usual = usualPerDay(points, last);
  if (usual === undefined) return undefined;
  const { from, to } = periodOf(terms.billed, terms.months, today);
  const known = Math.min(to, Math.max(from, last));
  const read = total(spans, from, known);
  const year = total(spans, known - YEAR, to - YEAR);
  const guessed = (to - from - read.days - year.days) * usual;
  const use = read.use + year.use + guessed;
  return {
    from,
    to,
    cost: use / 1000 * terms.price + terms.months * terms.fee,
    read: read.use,
    lastYear: year.use,
    guessed,
  };
}

/** Says what an estimate is made of. */
export function explain(bill: Bill, unit: string): string {
  const { from, read, lastYear, guessed } = bill;
  const inUnits = (use: number) => `${grouped(Math.round(use / 1000))} ${unit}`;
  let text = `Read since ${shortDate(from)}: ${inUnits(read)}.`;
  if (lastYear >= 500) text += ` To come, as last year: ${inUnits(lastYear)}.`;
  if (guessed >= 500) {
    text += ` For other days, the average: ${inUnits(guessed)}.`;
  }
  return text;
}

/** The period that this day is in. All periods have the same length. */
function periodOf(
  billed: string,
  months: number,
  today: number,
): { from: number; to: number } {
  const start = Temporal.PlainDate.from(billed);
  const now = dateOf(today);
  const passed = (now.year - start.year) * 12 + now.month - start.month -
    (now.day < start.day ? 1 : 0);
  const periods = Math.floor(passed / months);
  return {
    from: dayNumber(start.add({ months: periods * months })),
    to: dayNumber(start.add({ months: (periods + 1) * months })),
  };
}

/** The top of the chart: a round number that no step passes. */
export function topOf(spans: readonly Span[], end: number): number {
  let most = 1;
  for (const { from, to, use } of spans) {
    if (to > end - 2 * YEAR) most = Math.max(most, use / (to - from));
  }
  let unit = 1;
  while (unit * 10 < most) unit *= 10;
  return unit *
    ([1, 1.2, 1.6, 2, 3, 4, 6, 8].find((one) => unit * one >= most) ?? 10);
}

/**
 * A step for each span in the year that ends on the day `end`. The drawing is
 * 364 wide, one for each day, and 150 high. `fill` closes each step at the
 * bottom. Without it, the steps are a line.
 */
export function steps(
  spans: readonly Span[],
  end: number,
  top: number,
  fill: boolean,
): string {
  const start = end - YEAR;
  let path = "M0 150";
  let at = -1;
  for (const span of spans) {
    if (span.to <= start || span.from >= end) continue;
    const from = Math.max(0, span.from - start);
    const to = Math.min(YEAR, span.to - start);
    const y = Math.round(150 - 150 * span.use / (span.to - span.from) / top);
    if (fill) path += `M${from} 150V${y}H${to}V150Z`;
    // A line goes on from the span before, if there is no gap.
    else path += from === at ? `V${y}H${to}` : `M${from} ${y}H${to}`;
    at = to;
  }
  return path;
}

/** Where a month begins in the chart, in percent from the left. */
export function monthMark(
  end: number,
  months: number,
): { left: number; month: number } {
  const start = end - YEAR;
  const { year, month } = dateOf(start);
  const first = new Temporal.PlainDate(year, month, 1).add({ months });
  return {
    left: 100 * (dayNumber(first) - start) / YEAR,
    month: first.month,
  };
}

/** The readings of one meter by day, or the example if nothing is saved. */
export function pointsOf(
  readings: readonly (Point & { kind: Kind })[],
  kind: Kind,
  today: number,
): Point[] {
  if (readings.length === 0) return exampleOf(kind, today);
  const points: Point[] = [];
  for (const row of readings) {
    if (row.kind !== kind) continue;
    const { day, value, isNew, oldEnd } = row;
    points.push({ day, value, isNew, oldEnd });
  }
  return points.toSorted((a, b) => a.day - b.day);
}

/** What a tab and a row say about the days before a reading. */
export function rateText(
  spans: readonly Span[],
  day: number | undefined,
  kind: Kind,
): string {
  const span = spans.find(({ to }) => to === day);
  return span === undefined
    ? "no use yet"
    : `${daily(span.use / (span.to - span.from), kind)} a day`;
}

/** Two years of readings that look real, the last one twelve days ago. */
export function exampleOf(kind: Kind, today: number): Point[] {
  const days: number[] = [];
  let day = today - 12;
  for (let i = 0; i < 28; i++) {
    days.push(day);
    // Nobody reads a meter on the same day of each month.
    day -= 22 + (i * 17) % 13;
  }
  const points: Point[] = [];
  let value = kind === "Electricity" ? 18240600 : 4107350;
  for (const next of days.toReversed()) {
    const before = points.at(-1);
    if (before !== undefined) {
      const middle = dateOf(Math.round((before.day + next) / 2));
      // This home has used a little less since last year.
      const change = next > today - YEAR ? 0.9 : 1;
      const rate = perDay(kind, middle.month) * change *
        (0.95 + (next * 37) % 11 / 100);
      value += Math.round(rate * (next - before.day));
    }
    points.push({ day: next, value });
  }
  return points;
}

/** What the example uses on a day of each month, in thousandths. */
function perDay(kind: Kind, month: number): number {
  const electricity = "115 110 98 86 79 74 72 75 82 93 106 119";
  const gas = "78 71 52 30 13 7 6 6 12 31 54 72";
  const water = "2.7 2.7 2.7 2.8 3.1 3.4 3.6 3.3 3 2.8 2.7 2.9";
  const text = kind === "Electricity"
    ? electricity
    : kind === "Gas"
    ? gas
    : water;
  return 100 * Number(text.split(" ")[month - 1] ?? "");
}
