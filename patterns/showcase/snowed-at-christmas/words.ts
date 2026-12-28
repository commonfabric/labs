/** The words that people choose from, and what the station makes of them. */

import { CHRISTMAS, weekName } from "./calendar.ts";
import type { Kind } from "./schemas.ts";

/** How warm a week was, in words that a person would use. */
export function warmthWords(step: number): string {
  if (step === 0) return "the harbor froze";
  if (step === 1) return "frost on the nets";
  if (step === 2) return "raincoat weather";
  if (step === 3) return "sweater weather";
  if (step === 4) return "shirtsleeves";
  return "we swam";
}

/** The temperatures that a step of warmth stands for. */
export function warmthRange(step: number): string {
  if (step === 0) return "under −8°";
  if (step === 1) return "−8° to −2°";
  if (step === 2) return "−2° to 4°";
  if (step === 3) return "4° to 10°";
  if (step === 4) return "10° to 16°";
  return "16° or more";
}

/** The step of warmth that a temperature falls in. */
export function warmthOf(temperature: number): number {
  return Math.max(0, Math.min(5, Math.floor((temperature + 14) / 6)));
}

/** How deep the snow was, measured on a house. */
export function snowWords(step: number): string {
  if (step === 0) return "bare ground";
  if (step === 1) return "a dusting";
  if (step === 2) return "over the shoes";
  if (step === 3) return "up to the knees";
  if (step === 4) return "up to the window sill";
  return "over the door handle";
}

/** The depths that a step of snow stands for. */
export function snowRange(step: number): string {
  if (step === 0) return "none";
  if (step === 1) return "1 to 4 cm";
  if (step === 2) return "5 to 19 cm";
  if (step === 3) return "20 to 59 cm";
  if (step === 4) return "60 to 104 cm";
  return "105 cm or more";
}

/** The text with a capital letter at the start. */
export function capital(text: string): string {
  return `${text.slice(0, 1).toUpperCase()}${text.slice(1)}`;
}

/** The step of snow that a depth falls in. */
export function snowOf(depth: number): number {
  if (depth < 1) return 0;
  if (depth < 5) return 1;
  if (depth < 20) return 2;
  if (depth < 60) return 3;
  return depth < 105 ? 4 : 5;
}

/** The depths in centimeters that stand for the steps of snow in a drawing. */
const DEPTHS = "  0  3 12 45 90122";

/** The depth for a step of snow. It is 0 for -1, which stands for no answer. */
export function snowDepth(step: number): number {
  return Number(DEPTHS.slice(step * 3, step * 3 + 3));
}

/** The answers to how many Christmases had snow on the ground. */
export function christmasWords(step: number): string {
  if (step === 0) return "Every one of them";
  if (step === 1) return "Two out of three";
  if (step === 2) return "About half";
  if (step === 3) return "One out of three";
  return "Hardly any";
}

/** The answer that fits a number of white Christmases. */
export function christmasOf(white: number, all: number): number {
  const share = all === 0 ? 0 : white / all;
  if (share > 0.95) return 0;
  if (share >= 0.58) return 1;
  if (share >= 0.42) return 2;
  return share >= 0.25 ? 3 : 4;
}

/** The answers to how much colder the first thirty winters were. */
export function winterWords(step: number): string {
  if (step === 0) return "No colder";
  if (step === 1) return "One degree colder";
  if (step === 2) return "Two degrees colder";
  if (step === 3) return "Four degrees colder";
  return "Ten degrees colder";
}

/** The answer that fits a difference in °C. */
export function winterOf(difference: number): number {
  if (difference < 0.5) return 0;
  if (difference < 1.5) return 1;
  if (difference < 3) return 2;
  return difference < 7 ? 3 : 4;
}

/** What someone claimed, as one line of text. */
export function claimWords(
  kind: Kind,
  warmth: number,
  snow: number,
  guess: number,
): string {
  if (kind === "christmas") return christmasWords(guess);
  if (kind === "winters") return winterWords(guess);
  if (warmth < 0) return snowWords(snow);
  if (snow < 0) return warmthWords(warmth);
  return `${warmthWords(warmth)}, ${snowWords(snow)}`;
}

/** Whether every remembered detail of a week fits the station's reading. */
export function fits(
  warmth: number,
  snow: number,
  temperature: number,
  depth: number,
): boolean {
  return (warmth < 0 || warmth === warmthOf(temperature)) &&
    (snow < 0 || snow === snowOf(depth));
}

/** Stands for the name of a person whose profile gives none. */
export const NO_NAME = "A visitor";

/** How old someone was, such as "19" or "not born yet". */
export function age(years: number): string {
  if (years < 0) return "not born yet";
  return years === 0 ? "in the cradle" : `${years}`;
}

/** A number of things, such as "1 memory" or "7 memories". */
export function count(n: number, one: string, many: string): string {
  return `${n} ${n === 1 ? one : many}`;
}

/** A temperature with a real minus sign, such as "−3.3 °C". */
export function degrees(temperature: number): string {
  const size = Math.abs(temperature).toFixed(1);
  return `${temperature <= -0.05 ? "−" : ""}${size} °C`;
}

/** What a memory is about, such as "Christmas 1978". */
export function placeWords(kind: Kind, start: number, week: number): string {
  if (kind === "christmas") return "Every Christmas";
  if (kind === "winters") return "Every winter";
  return week === CHRISTMAS ? `Christmas ${start}` : weekName(start, week);
}

/** Who remembers what, such as "Dag, 19: up to the window sill". */
export function sourceWords(
  name: string,
  years: number,
  claim: string,
): string {
  return `${name}, ${age(years)}: ${claim}`;
}

/** What a person gives up by writing a memory down. */
export function warning(kind: Kind): string {
  if (kind === "week") {
    return "Nobody can change it after you open the station's book.";
  }
  return kind === "christmas"
    ? "Then you can open every Christmas in the station's book. You can no longer write memories of one."
    : "Then you can open the entire book. You can no longer write memories of a week, so take this question last.";
}

/** What the page asks about, where a week is Christmas. */
export function questionWords(kind: Kind, start: number): string {
  if (kind === "week") return `Christmas ${start}`;
  return kind === "christmas"
    ? "How many Christmases had snow on the ground?"
    : "How much colder were the first thirty winters than the last thirty?";
}

/** A reading, such as "−3.3 °C, 12 cm of snow". */
export function readingWords(temperature: number, depth: number): string {
  return `${degrees(temperature)}, ${
    depth === 0 ? "no snow" : `${depth} cm of snow`
  }`;
}
