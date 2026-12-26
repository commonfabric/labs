/** Stored rows shared by the two knitters of one sweater. */

import type {
  BlobRef,
  Principal,
  RepresentsCurrentUser,
} from "@commonfabric/pattern-language";

/**
 * What a person's public profile exports (`patterns/system/profile`). Nothing
 * here reads `picture`, but without it the server refuses the whole page.
 */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Which arm a sleeve is for. */
export type Side = "left" | "right";

/**
 * One round of the chart. `repeat` holds the twelve stitches of the motif as
 * they appear on the chart from left to right, one letter per stitch: `w` for
 * white, `b` for blue and `r` for rust. The seventh letter is the middle of the
 * star, and the letters mirror around it.
 */
export interface Round {
  /** Counts from the first round above the cuff. */
  number: number;
  repeat: string;
  /** The part of the sleeve this round belongs to. */
  band: string;
}

/** One sleeve and how far it has come. */
export interface Sleeve {
  side: Side;
  /** The name from the knitter's own profile, or empty for a free sleeve. */
  knitter: string;
  /** The example knitter who began it, or empty for a sleeve begun here. */
  example: string;
  /** Stitches in ten centimeters of the knitter's own fabric. */
  gauge: number;
  /** The last finished round, or zero after the cuff. */
  done: number;
}

/** The person who knits a sleeve. Only they can report its progress. */
export interface Seat {
  side: Side;
  principal: RepresentsCurrentUser<Principal>;
}

/**
 * What the other knitter does about a marked mistake.
 *
 * - `open`: they have not decided and have not reached the round.
 * - `same`: they knit it too, so both sleeves have it.
 * - `chart`: they follow the chart.
 * - `passed`: they had finished the round before the mistake was marked.
 * - `family`: an earlier sweater had it, and it is now part of the chart.
 */
export type Answer = "open" | "same" | "chart" | "passed" | "family";

/** Neighboring stitches that were knit in the round's other yarn. */
export interface Slip {
  round: number;
  /** The sleeve on which it happened. */
  side: Side;
  /** The name of the person who knit it. */
  by: string;
  /**
   * The first wrong stitch in knitting order, counted from the middle of the
   * sleeve. Knitting runs toward lower numbers.
   */
  from: number;
  /** The last wrong stitch, equal to or below `from`. */
  to: number;
  /** The yarns that were used, one letter per stitch in knitting order. */
  yarns: string;
  /** The yarns that the chart asks for on the same stitches. */
  charted: string;
  answer: Answer;
  /** What the knitter says about it. */
  story: string;
  /** Whose sweater a `family` change came from, and empty for the others. */
  since: string;
}

/** Advice pinned to a round for both knitters. */
export interface Note {
  round: number;
  /** The sleeve of the knitter who wrote it. */
  side: Side;
  /** The name of the person who wrote it. */
  by: string;
  text: string;
}

/** A finished sweater made from this chart. */
export interface Sweater {
  wearer: string;
  year: number;
  story: string;
}
