/** What the station and the regulars write down. */

import type { BlobRef, Principal } from "@commonfabric/pattern-language";

/**
 * One winter in the station's book, from July to June. A page holds the
 * measurements, so nothing outside the server may learn a page's row. No view
 * lists pages, no export returns them, and no other row refers to one.
 */
export interface Page {
  /** The year of the winter's first July. */
  start: number;
  /** The average temperature of each week in °C, from the first week of July. */
  temps: number[];
  /** The snow on the ground each week, in centimeters. */
  snows: number[];
  /** The page as `colors` and `figures` draw it, ready for the chart. */
  colors: string;
  darks: string;
  lights: string;
  /** The snow at Christmas, or -1 while the page does not reach it. */
  christmas: number;
  /** The average from December to February, or `NO_WINTER` before its end. */
  winter: number;
}

/** Stands for the average of a winter that is not over. */
export const NO_WINTER = 99;

/**
 * What the entire book says, counted whenever it changes. There is one row, and
 * like a page it stays on the server.
 */
export interface Totals {
  /** Christmases in the book. */
  christmases: number;
  /** What the station says about all Christmases, such as "31 of 65". */
  white: string;
  /** What it says about all winters, and the averages behind that. */
  warming: string;
  averages: string;
  /** The answers that fit these numbers, as steps of the scales in words.ts. */
  often: number;
  colder: number;
}

/** A keeper's remark beside one week. Like a page, it stays on the server. */
export interface Remark {
  start: number;
  week: number;
  text: string;
}

/** The public side of a page: how many weeks it holds, and none of them. */
export interface Shelf {
  start: number;
  weeks: number;
  /** The hidden weeks as `covers` draws them, ready for the chart. */
  cover: string;
}

/**
 * What a person's public profile exports (`patterns/system/profile`). Nothing
 * here reads the picture, but without the field the page finds no profile.
 */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Someone who signed the guest list. */
export interface Regular {
  who: Principal;
  name: string;
}

/** One week, all Christmases, or all winters. */
export type Kind = "week" | "christmas" | "winters";

/**
 * What someone remembers. After it is stored, only `opened`, `struck` and its
 * author's name change.
 */
export interface Memory {
  by: Principal;
  name: string;
  /** Who remembers what, such as "Dag, 19: up to the window sill". */
  source: string;
  kind: Kind;
  /** The winter and week of a memory of one week. */
  start: number;
  week: number;
  /** The remembered weather as a step of its scale, or -1 for none. */
  warmth: number;
  snow: number;
  /** The answer about all Christmases or all winters, or -1 for a week. */
  guess: number;
  /** How many memories of the same week there were before. */
  earlier: number;
  text: string;
  /** How many weeks the book held at the time. */
  known: number;
  /** Whether its author has looked at what the station measured. */
  opened: boolean;
  /** Whether the reading of the week no longer counts. See `Strike`. */
  struck: boolean;
}

/** Someone who says that the station was wrong in one week. */
export interface Doubt {
  by: Principal;
  name: string;
  start: number;
  week: number;
}

/** A week whose reading no longer counts, because three people doubt it. */
export interface Strike {
  start: number;
  week: number;
}
