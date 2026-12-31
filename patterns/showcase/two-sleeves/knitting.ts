/**
 * Stitch arithmetic for a sleeve knit in the round from the cuff up.
 *
 * Both knitters get thirty rounds to ten centimeters, so they share the rounds
 * of the chart. Their stitches differ in width: a knitter who pulls the unused
 * yarn tighter gets a narrower stitch and needs more of them for the same
 * sleeve. Every count here follows from that one number, the gauge.
 *
 * Stitches are placed by their offset from the middle of the sleeve, where the
 * motif has its center. A round of `n` stitches runs from offset `n / 2` down to
 * `1 - n / 2`, because the chart is read from right to left.
 */

import { ROUNDS } from "./chart.ts";
import type { Side, Slip } from "./schemas.ts";

/** Stitches in one repeat of the chart. */
export const REPEAT = 12;

/** The round in which the sleeve first gets wider. */
const FIRST_INCREASE = 10;

/** Stitches in the first round: 27.5 cm around, in whole repeats. */
export function castOn(gauge: number): number {
  return Math.round(gauge * 2.75 / REPEAT) * REPEAT;
}

/** Rounds that add two stitches on the way to 37 cm around the upper arm. */
function increases(gauge: number): number {
  return Math.round(gauge * 3.7 / 2) - castOn(gauge) / 2;
}

/** Rounds from one increase to the next. */
export function increaseEvery(gauge: number): number {
  return Math.floor((ROUNDS - FIRST_INCREASE) / (increases(gauge) - 1));
}

/** Increase rounds up to and including this round. */
function increasesBy(gauge: number, round: number): number {
  return round < FIRST_INCREASE ? 0 : Math.min(
    increases(gauge),
    Math.floor((round - FIRST_INCREASE) / increaseEvery(gauge)) + 1,
  );
}

/** Whether this round adds a stitch at its start and at its end. */
export function isIncrease(gauge: number, round: number): boolean {
  return increasesBy(gauge, round) > increasesBy(gauge, round - 1);
}

/** Stitches in this round, with its own increases counted. */
export function stitchesIn(gauge: number, round: number): number {
  return castOn(gauge) + 2 * increasesBy(gauge, round);
}

/** Stitches on either side of the middle one when the sleeve lies flat. */
export function halfFront(gauge: number, round: number): number {
  return Math.floor((stitchesIn(gauge, round) - 2) / 4);
}

/** A stitch's place in the round, counted from one in knitting order. */
export function stitchNumber(size: number, offset: number): number {
  return size / 2 - offset + 1;
}

/** The offset of a stitch counted from the start of the round. */
export function offsetOf(size: number, stitch: number): number {
  return size / 2 - stitch + 1;
}

/** The yarn the chart asks for at an offset. */
export function yarnAt(repeat: string, offset: number): string {
  const column = ((offset + 6) % REPEAT + REPEAT) % REPEAT;
  return repeat.slice(column, column + 1);
}

/** The round's other yarn, or the same one where the round has only one. */
function otherYarn(repeat: string, yarn: string): string {
  return repeat.split("").find((other) => other !== yarn) ?? yarn;
}

/** The yarns used when a run of stitches is knit in the wrong color. */
export function swapped(repeat: string, from: number, to: number): string {
  return repeat.repeat(2).split("").map((_, i) => from - i)
    .filter((offset) => offset >= to)
    .map((offset) => otherYarn(repeat, yarnAt(repeat, offset)))
    .join("");
}

/** The yarns the chart asks for over a run, in knitting order. */
export function charted(repeat: string, from: number, to: number): string {
  return repeat.repeat(2).split("").map((_, i) => from - i)
    .filter((offset) => offset >= to)
    .map((offset) => yarnAt(repeat, offset))
    .join("");
}

/** Whether a sleeve has this change, or will have it when it gets there. */
export function appliesTo(slip: Slip, side: Side): boolean {
  return slip.side === side || slip.answer === "same" ||
    slip.answer === "family";
}

/**
 * Whether both sleeves have the change, given the rounds finished on the other
 * sleeve. A knitter who decides to copy a change has it only after that round.
 */
export function onBoth(slip: Slip, finished: number): boolean {
  return slip.answer === "family" ||
    slip.answer === "same" && finished >= slip.round;
}

/** The shortest run of stitches that this round repeats. */
export function period(repeat: string): number {
  return [1, 2, 3, 4, 6].find((n) =>
    repeat.slice(n) + repeat.slice(0, n) === repeat
  ) ?? REPEAT;
}

/**
 * The offset where the first whole repeat starts. That is the right edge of the
 * boxed repeat on the chart, five stitches before the middle. A round that only
 * alternates two yarns repeats from its first stitch.
 */
function repeatStart(size: number, repeat: string): number {
  return period(repeat) <= 2 ? size / 2 : 5;
}

/** The stitches to repeat, in knitting order. */
export function phrase(size: number, repeat: string): string {
  return repeat.slice(0, period(repeat)).split("")
    .map((_, i) => yarnAt(repeat, repeatStart(size, repeat) - i)).join("");
}

/** Stitches before the first whole repeat. */
export function leadIn(size: number, repeat: string): number {
  return (size / 2 - repeatStart(size, repeat)) % period(repeat);
}

/** Whole repeats in a round. */
export function repeats(size: number, repeat: string): number {
  return Math.floor((size - leadIn(size, repeat)) / period(repeat));
}

/** Stitches after the last whole repeat. */
export function leadOut(size: number, repeat: string): number {
  return size - leadIn(size, repeat) - repeats(size, repeat) * period(repeat);
}

/** Splits a line of stitches where the yarn changes. */
export function runs(line: string): string[] {
  return line.split("").reduce(
    (out: string, yarn: string, i: number) =>
      i > 0 && line.slice(i - 1, i) !== yarn ? `${out} ${yarn}` : out + yarn,
    "",
  ).split(" ").filter((run) => run !== "");
}

/** The word for a yarn. */
export function yarnName(yarn: string): string {
  return yarn === "b" ? "blue" : yarn === "r" ? "rust" : "white";
}

/**
 * Reads a line of stitches aloud, as in "3 white, 1 blue". The space after a
 * count does not break, so a count never ends a line without its color.
 */
export function spoken(line: string): string {
  return runs(line).map((run) =>
    `${run.length}\u00a0${yarnName(run.slice(0, 1))}`
  )
    .join(", ");
}

/**
 * The repeats of `count` rounds from `first` upward, in one string of twelve
 * letters each. Rounds outside the chart are blank.
 */
export function rowsFrom(chart: string, first: number, count: number): string {
  return " ".repeat(count).split("").map((_, i) =>
    first + i >= 1 && first + i <= ROUNDS
      ? chart.slice((first + i - 1) * REPEAT, (first + i) * REPEAT)
      : " ".repeat(REPEAT)
  ).join("");
}
