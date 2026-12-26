/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A network without lines, for a person who was given one.
 *
 * `start` holds the text of the first line, in which the person who gave it
 * is a line of the new network.
 */

import {
  type Default,
  type InstanceRef,
  pattern,
  type PerSpace,
  type Principal,
  type Verb,
} from "@commonfabric/pattern-language";

import type { LinePage } from "./given-state.ts";
import { networkView } from "./network.tsx";
import type {
  Gift,
  Giving,
  Line,
  Personal,
  Photo,
  Session,
  Sources,
  Stop,
} from "./state.ts";

interface BlankState extends Personal, Session, Sources {
  owner: PerSpace<Default<string, "">>;
  year: PerSpace<Default<number, 2026>>;
  lines: PerSpace<Default<Line[], []>>;
  stops: PerSpace<Default<Stop[], []>>;
  photos: PerSpace<Default<Photo[], []>>;
  gifts: PerSpace<Default<Gift[], []>>;
  giving: PerSpace<Default<Giving[], []>>;
  free: PerSpace<Default<number, 1>>;
  start: Default<string, "">;
  started: PerSpace<Default<boolean, false>>;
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

export default pattern<BlankState, Network>(networkView);
