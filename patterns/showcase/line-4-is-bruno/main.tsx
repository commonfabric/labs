/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Line 4 Is Bruno: a year drawn as a transit network.
 *
 * Every line is a person or something else that runs through the year, and
 * every stop is a day on it. A line can be given to the person it is about,
 * who receives that line and nothing else.
 */

import {
  type Default,
  type InstanceRef,
  pattern,
  type PerSpace,
  type Principal,
  type Verb,
} from "@commonfabric/pattern-language";

import type { Lines, Stops } from "./carmens-year.ts";
import type { LinePage } from "./given-state.ts";
import { networkView } from "./network.tsx";
import type {
  Gift,
  Giving,
  Personal,
  Photo,
  Session,
  Sources,
  Stop,
} from "./state.ts";

interface CarmensState extends Personal, Session, Sources {
  owner: PerSpace<Default<string, "">>;
  year: PerSpace<Default<number, 2026>>;
  lines: PerSpace<Lines>;
  stops: PerSpace<Stops>;
  photos: PerSpace<Default<Photo[], []>>;
  gifts: PerSpace<Default<Gift[], []>>;
  giving: PerSpace<Default<Giving[], []>>;
  free: PerSpace<Default<number, 8>>;
  start: Default<string, "">;
  started: PerSpace<Default<boolean, true>>;
}

interface Network {
  owner: string;
  /** What the person who gets the chosen line is about to receive. */
  letter: string;
  /** The rows of pasted text that could not be read. */
  unread: string;
  chooseLine: Verb<{ line: number }>;
  openStop: Verb<{ stop: Stop; line: number; spot: string; year: number }>;
  setZoom: Verb<{ size: string; month: number; year: number }>;
  pan: Verb<{ steps: number; year: number }>;
  lift: Verb<{ year: number }>;
  dropOn: Verb<{ column: number }>;
  given: Verb<
    {
      root: string;
      subjects: { role: string; subject: Principal }[];
      target?: InstanceRef<LinePage>;
    }
  >;
}

export default pattern<CarmensState, Network>(networkView);
