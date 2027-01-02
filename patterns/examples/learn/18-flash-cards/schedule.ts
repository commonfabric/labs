/**
 * Decides when a card comes back. Each time that somebody knows a word, the
 * pause before the next question gets longer.
 */

/**
 * How well a card is known. `kind` tells the two forms apart, and only a known
 * card has `days`. A card that nobody has answered yet has no progress.
 */
export type Progress =
  | { kind: "learning"; due: number }
  | { kind: "known"; due: number; days: number };

export type Answer = "again" | "good" | "easy";

const MINUTE = 60;
const DAY = 86400;

/** The days before the next question, for a card that was known. */
function pause(progress: Progress | undefined, answer: Answer): number {
  const factor = answer === "easy" ? 4 : 2;
  if (progress === undefined || progress.kind === "learning") {
    return factor - 1;
  }
  // After the check of `kind`, `progress` has the field `days`.
  return progress.days * factor;
}

/** The progress after an answer at the time `now`, in seconds since 1970. */
export function after(
  progress: Progress | undefined,
  answer: Answer,
  now: number,
): Progress {
  if (answer === "again") return { kind: "learning", due: now + MINUTE };
  const days = pause(progress, answer);
  return { kind: "known", due: now + days * DAY, days };
}

/** Such as "1 minute" or "4 days". */
export function inWords(seconds: number): string {
  if (seconds <= MINUTE) return "1 minute";
  if (seconds < 90 * MINUTE) return `${Math.ceil(seconds / MINUTE)} minutes`;
  if (seconds < 0.9 * DAY) return `${Math.ceil(seconds / 3600)} hours`;
  const days = Math.round(seconds / DAY);
  return days === 1 ? "1 day" : `${days} days`;
}
