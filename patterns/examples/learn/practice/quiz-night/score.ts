/** Who came closest. This needs the answers, so it runs only for a reader. */

import type { Principal } from "@commonfabric/pattern-language";

import type { Answer } from "./game.ts";

/** How many questions give points, about one evening. */
export const EVENING = 20;

/**
 * The page shows so many of the newest answers, which is more than a table has
 * players. The points count all answers.
 */
export const TABLE = 100;

/** What the page shows about the answers, apart from the answers themselves. */
export interface Result {
  /** The right number of the newest question. */
  truth: number;
  /** The smallest distance from it among those who guessed. */
  best: number;
  low: number;
  high: number;

  /** Who came closest, once for each point of the evening. */
  won: Principal[];
}

/** The right number: stored with the question, or the answer of who asked it. */
function truthOf(round: Answer[]): number {
  const right = round.find((a) => a.right === true);
  return right?.number ?? round.at(0)?.question.number ?? 0;
}

/**
 * How far an answer is from the right number. Rounded, because 0.3 - 0.2 is a
 * little less than 0.2 - 0.1 in a computer, and two players would not be equal.
 */
export function offBy(answer: Answer, truth: number): number {
  return Math.round(Math.abs(answer.number - truth) * 1000) / 1000;
}

/** The smallest distance from the right number among those who guessed. */
function closest(round: Answer[], truth: number): number {
  let best: number | undefined = undefined;
  for (const answer of round) {
    if (answer.right === true) continue;
    const off = offBy(answer, truth);
    if (best === undefined || off < best) best = off;
  }
  return best ?? 0;
}

/** The players who came closest. Two can be equally close. */
function winners(round: Answer[]): Principal[] {
  const truth = truthOf(round);
  const best = closest(round, truth);
  return round
    .filter((a) => a.right !== true && offBy(a, truth) === best)
    .map((a) => a.by);
}

/**
 * Goes through the answers once, for the whole page. Those to one question
 * follow each other in the list, because the next question waits for the last
 * answer. So this goes back from the end and stops after an evening. A page that
 * goes through all answers of a year, or once through them for each player, is
 * too much work for the server, and then it opens for nobody.
 */
export function resultOf(answers: Answer[]): Result {
  const won: Principal[] = [];
  let newest: Answer[] = [];
  let round: Answer[] = [];
  let questions = 0;
  for (let i = answers.length - 1; i >= -1; i--) {
    const answer = i < 0 ? undefined : answers[i];
    const before = round.at(0);
    if (before !== undefined && before.question !== answer?.question) {
      for (const by of winners(round)) won.push(by);
      if (questions === 0) newest = round;
      questions++;
      if (questions === EVENING) break;
      round = [];
    }
    if (answer !== undefined) round.push(answer);
  }
  const truth = truthOf(newest);
  let low = truth;
  let high = truth;
  for (const answer of newest) {
    low = Math.min(low, answer.number);
    high = Math.max(high, answer.number);
  }
  return { truth, best: closest(newest, truth), low, high, won };
}

/** Where a number stands between the smallest and the largest, in percent. */
export function placeOf(number: number, { low, high }: Result): number {
  // Rounded, because the styles use this in `calc()`. A very small share would be
  // written as "1.6e-8", and the server refuses the page for that in a `calc()`.
  return high === low
    ? 50
    : Math.round((number - low) / (high - low) * 1000) / 10;
}
