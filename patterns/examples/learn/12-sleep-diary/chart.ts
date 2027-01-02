/** Turns nights into the bars of the chart, and the bars into a drawing. */

import { clock } from "./times.ts";

/**
 * One night. Both times are minutes from midnight, and a time before midnight
 * is negative. So 23:15 is -45, and no calculation has to pass midnight.
 */
export interface Night {
  /**
   * The day of waking up, as a date field writes it: "2027-01-23". An index
   * can find a row by a text, and not by a `Temporal.PlainDate`.
   */
  morning: string;
  asleep: number;
  awake: number;
}

/** What the chart and the averages need of a night. */
interface Bar {
  /** Days before the last day of the chart, from 0 to 29. */
  ago: number;
  weekend: boolean;
  asleep: number;
  awake: number;
}

/** A month that looks real and ends on the day `end`. */
export function exampleMonth(end: Temporal.PlainDate): Bar[] {
  const bars: Bar[] = [];
  for (let ago = 29; ago >= 0; ago--) {
    const morning = end.subtract({ days: ago });
    // Nobody writes down every night.
    if (morning.day % 12 === 5) continue;
    const weekend = morning.dayOfWeek >= 6;
    const later = weekend ? 75 : 0;
    bars.push({
      ago,
      weekend,
      asleep: -70 + later + (morning.day * 37) % 55,
      awake: 385 + later + (morning.day * 23) % 45,
    });
  }
  return bars;
}

/** The bars of these nights, which are at most 29 days before the day `end`. */
export function lastMonth(nights: Night[], end: Temporal.PlainDate): Bar[] {
  const bars: Bar[] = [];
  for (const { morning, asleep, awake } of nights) {
    const day = Temporal.PlainDate.from(morning);
    const ago = day.until(end).days;
    bars.push({ ago, weekend: day.dayOfWeek >= 6, asleep, awake });
  }
  return bars;
}

export function average(numbers: number[]): number {
  let sum = 0;
  for (const number of numbers) sum += number;
  return numbers.length === 0 ? 0 : sum / numbers.length;
}

/**
 * The place of a time in the chart, which goes from 9 PM to 11 AM. Any other
 * time is put at the edge, so sleep in the afternoon is only a dot there.
 */
export function down(minutes: number): number {
  return Math.max(0, Math.min(840, minutes + 180)) / 4;
}

/**
 * One line for each night, from falling asleep to waking up. A path can hold
 * any number of lines: M moves to a place, and V draws up or down from there.
 * A path has to begin with M, so a chart without nights has the path "M0 0".
 */
export function lines(bars: Bar[], weekend: boolean): string {
  let path = "M0 0";
  for (const bar of bars) {
    if (bar.weekend !== weekend) continue;
    path += `M${295 - bar.ago * 10} ${down(bar.asleep)}V${down(bar.awake)}`;
  }
  return path;
}

/** Such as "1/23". */
export function shortDate(date: Temporal.PlainDate): string {
  return `${date.month}/${date.day}`;
}

/** Such as "6 AM", for the edge of the chart. */
export function hourName(minutes: number): string {
  return clock(minutes).replace(":00", "");
}
