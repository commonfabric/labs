/** Reads the station's lines and counts what is in its book. */

import { FIRST, placeOfDate, WEEKS } from "./calendar.ts";
import { count } from "./words.ts";

/** People who must say that the station was wrong before a reading is struck. */
export const DOUBTERS = 3;

/** One week's measurements, copied from a line of text. */
export interface Reading {
  /** The place in the book, or -1 for a line that cannot be read. */
  at: number;
  temperature: number;
  snow: number;
  remark: string;
  /** The line itself. */
  line: string;
}

/**
 * Reads a line such as "1978-12-23 -3.3 12 Measured twice." It holds the first
 * day of a week, the average temperature in °C, the snow in centimeters and
 * sometimes a remark.
 */
function readLine(line: string): Reading {
  const words = line.split(" ");
  const temperature = Number(words.at(1) ?? "?");
  const snow = Number(words.at(2) ?? "?");
  const clear = temperature > -60 && temperature < 60 && snow >= 0 &&
    snow < 1000 && line.slice(4, 5) === "-" && line.slice(7, 8) === "-";
  return {
    at: clear
      ? placeOfDate(
        Number(line.slice(0, 4)),
        Number(line.slice(5, 7)),
        Number(line.slice(8, 10)),
      )
      : -1,
    temperature,
    snow,
    remark: words.length > 3 ? words.slice(3).join(" ") : "",
    line,
  };
}

/** The measurements in a pasted text. Lines that start with # are comments. */
export function readLines(text: string): Reading[] {
  return text.split("\n").map((line) => line.trim())
    .filter((line) => line !== "" && !line.startsWith("#"))
    .map((line) => readLine(line));
}

/** The winter of a place in the book. */
export function winterAt(at: number): number {
  return FIRST + Math.floor(at / WEEKS);
}

/** Weeks in the book after some readings are copied, or -1 for a gap. */
export function weeksAfter(readings: Reading[], weeks: number): number {
  return readings.reduce(
    (next: number, { at }) =>
      next < 0 || at > next ? -1 : at === next ? next + 1 : next,
    weeks,
  );
}

/** Weeks that can be copied at once. A larger event does not fit its budget. */
export const MOST_WEEKS = 104;

/** Why some readings cannot be copied, or nothing. */
export function pasteProblem(readings: Reading[], weeks: number): string {
  if (readings.length === 0) return "There are no measurements in this text.";
  if (readings.length > MOST_WEEKS) {
    return `Copy at most ${MOST_WEEKS} weeks at a time.`;
  }
  const unclear = readings.find((reading) => reading.at < 0);
  if (unclear !== undefined) return `This line is unclear: ${unclear.line}`;
  return weeksAfter(readings, weeks) < 0
    ? "Weeks are missing between the book and these lines."
    : "";
}

/** What the keeper's tab holds after its lines were copied into the book. */
export const COPIED = "Copied into the book.";

/** The first words of what the keeper reads about lines that fit. */
export const READY = "Ready to copy: ";

/** What the keeper reads about the pasted text before copying it. */
export function pasteWords(text: string, weeks: number): string {
  if (text === "" || text === COPIED) return text;
  const readings = readLines(text);
  const problem = pasteProblem(readings, weeks);
  return problem === ""
    ? `${READY}${count(readings.length, "week", "weeks")}.`
    : problem;
}

/** The first winter that some readings belong to, and the ones after it. */
export function wintersIn(readings: Reading[]): number[] {
  const places = readings.map((reading) => reading.at);
  const first = places.reduce((a: number, b) => Math.min(a, b), 1e6);
  const last = places.reduce((a: number, b) => Math.max(a, b), 0);
  const winter = winterAt(first);
  return ".".repeat(winterAt(last) - winter + 1).split("")
    .map((_, i) => winter + i);
}

/** A page's temperatures after readings of its winter are copied. */
export function newTemps(temps: number[], readings: Reading[]): number[] {
  const weeks = temps.length;
  const corrections = readings.filter((one) => one.at % WEEKS < weeks);
  const corrected = temps.map((old, week) =>
    corrections.findLast((one) => one.at % WEEKS === week)?.temperature ?? old
  );
  return corrected.concat(
    readings.filter((one) => one.at % WEEKS >= weeks)
      .map((one) => one.temperature),
  );
}

/** A page's snow after readings of its winter are copied. */
export function newSnows(snows: number[], readings: Reading[]): number[] {
  const weeks = snows.length;
  const corrections = readings.filter((one) => one.at % WEEKS < weeks);
  const corrected = snows.map((old, week) =>
    corrections.findLast((one) => one.at % WEEKS === week)?.snow ?? old
  );
  return corrected.concat(
    readings.filter((one) => one.at % WEEKS >= weeks).map((one) => one.snow),
  );
}

/** The average of some numbers. */
export function average(numbers: number[]): number {
  return numbers.length === 0
    ? 0
    : numbers.reduce((sum: number, n) => sum + n, 0) / numbers.length;
}
