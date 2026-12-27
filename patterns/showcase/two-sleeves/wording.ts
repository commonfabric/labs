/** Sentences and labels that the page builds from rounds and changes. */

import { ROUNDS } from "./chart.ts";
import {
  charted,
  leadIn,
  leadOut,
  offsetOf,
  phrase,
  repeats,
  runs,
  spoken,
  stitchNumber,
  swapped,
  yarnAt,
  yarnName,
} from "./knitting.ts";
import type { Side, Slip } from "./schemas.ts";

/** Stands in for the name of a knitter who has no profile. */
export const NO_NAME = "Someone without a profile";

/** Tells such a knitter where the name comes from. */
export const NO_PROFILE =
  "You have no profile yet, so the others will not see your name. To set one, open your personal space, choose Profile and save your name there.";

/** Squares in the strip of the round to knit. */
const SQUARES = 25;

// ---------------------------------------------------------------------------
// The round to knit
// ---------------------------------------------------------------------------

/**
 * The yarn of each square in the strip, from the right edge to the left, with
 * the round's change worked in. `center` is the offset in the middle square.
 */
export function shownYarns(
  repeat: string,
  center: number,
  changeFrom: number,
  changeYarns: string,
): string {
  return " ".repeat(SQUARES).split("").map((_, i) => center + 12 - i)
    .map((offset) =>
      offset <= changeFrom && offset > changeFrom - changeYarns.length
        ? changeYarns.slice(changeFrom - offset, changeFrom - offset + 1)
        : yarnAt(repeat, offset)
    ).join("");
}

/**
 * The counts to print on the squares of the strip. Within the boxed repeat each
 * run of one color shows its length on its last stitch. No run is longer than
 * nine, so every count is one digit.
 */
export function shownCounts(size: number, repeat: string): string {
  const line = phrase(size, repeat);
  return line.length <= 2 ? "" : " ".repeat(7) +
    runs(line).map((run) => `${run.length}`.padStart(run.length)).join("");
}

/** The repeat as short steps, as in `3w 1b 5w`. */
export function steps(size: number, repeat: string): string {
  return runs(phrase(size, repeat)).map((run) =>
    `${run.length}${run.slice(0, 1)}`
  ).join(" ");
}

/** One step in words, as in "3 white", or nothing past the last step. */
export function stepWords(step: string): string {
  return step === "" ? "" : `${step.slice(0, -1)} ${yarnName(step.slice(-1))}`;
}

/** What to knit before the repeats, which follow as tiles. */
export function beginWords(size: number, repeat: string): string {
  const before = leadIn(size, repeat);
  const line = phrase(size, repeat);
  return before === 0
    ? "Repeat from the start of the round:"
    : `Begin with ${spoken(line.slice(line.length - before))}. Then repeat:`;
}

/** What to knit after the last whole repeat. */
export function endWords(size: number, repeat: string): string {
  const after = leadOut(size, repeat);
  return after === 0
    ? ""
    : `End with ${spoken(phrase(size, repeat).slice(0, after))}.`;
}

/** How often to work the repeat. */
export function timesWords(size: number, repeat: string): string {
  const times = repeats(size, repeat);
  return times === 1 ? "once" : `${times} times`;
}

// ---------------------------------------------------------------------------
// Changes
// ---------------------------------------------------------------------------

/** Names stitches by counting from the start of the round. */
export function whichStitches(first: number, last: number): string {
  return first === last
    ? `stitch ${first}`
    : last - first === 1
    ? `stitches ${first} and ${last}`
    : `stitches ${first} to ${last}`;
}

/** Tells the yarns that were used from the ones the chart asks for. */
export function whatChanged(yarns: string, charted: string): string {
  return `${spoken(yarns)} instead of ${spoken(charted)}`;
}

/** Locates a change on a sleeve with this many stitches. */
export function changePlace(size: number, from: number, to: number): string {
  return whichStitches(stitchNumber(size, from), stitchNumber(size, to));
}

/** Says what picked stitches would be marked as. */
export function pickedWords(
  repeat: string,
  size: number,
  first: number,
  last: number,
): string {
  const from = offsetOf(size, first);
  const to = offsetOf(size, last);
  return whatChanged(swapped(repeat, from, to), charted(repeat, from, to));
}

/** Says where a change stands on the two sleeves. */
export function outcome(slip: Slip): string {
  const other: Side = slip.side === "left" ? "right" : "left";
  return slip.answer === "family"
    ? `Part of the chart since ${slip.since}'s sweater.`
    : slip.answer === "same"
    ? `The ${other} sleeve has it too, so they match.`
    : slip.answer === "chart"
    ? `The ${other} sleeve follows the chart.`
    : slip.answer === "passed"
    ? `The ${other} sleeve was already past it.`
    : `Not decided yet for the ${other} sleeve.`;
}

/** Says what a knitter decided about the other one's mistake. */
export function answerWords(answer: string): string {
  return answer === "same"
    ? "Your sleeve will match."
    : answer === "chart"
    ? "Your sleeve will follow the chart."
    : "What will your sleeve have?";
}

/** Counts the rounds until a knitter reaches one. */
export function roundsAway(done: number, round: number): string {
  const left = round - done - 1;
  return left <= 0
    ? "It is your next round."
    : left === 1
    ? "You reach it after one more round."
    : `You reach it in ${left} rounds.`;
}

/** Sums up both sleeves in one line. */
export function progressWords(left: number, right: number): string {
  return left === ROUNDS && right === ROUNDS
    ? "Both sleeves are finished."
    : `${left + right} of ${2 * ROUNDS} rounds knit.`;
}
