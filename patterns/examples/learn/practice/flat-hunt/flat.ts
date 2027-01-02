/** A flat as everybody can read it, and what follows from it. */

import type {
  Default,
  PerUser,
  Principal,
} from "@commonfabric/pattern-language";

import type { Person } from "../../people.ts";

/** An open rating. Everybody who can open the page can read it. */
export interface Vote {
  by: Principal;

  /** What the person was called when the ratings opened. */
  name: string;
  stars: number;
}

/** A flat. Everybody can read all of this, so no closed rating goes in here. */
export interface Flat {
  address: string;

  /** For each month, in whole units. Absent if the text does not say it. */
  rent?: number;
  good: string[];
  bad: string[];
  advert: string;

  /** Somebody else has it, or nobody here wants it. */
  gone: boolean;

  /** Goes up by one each time the friends rate the flat anew. */
  round: number;

  /** Who has rated the flat in this round, but not how. */
  rated: Principal[];

  /** Empty until everybody has rated the flat. */
  votes: Vote[];

  /** The open ratings of the round before. */
  before: Vote[];

  /** The stars from the person who looks at the page. Each person has their own. */
  mine: PerUser<Default<number, 0>>;
}

/** Whether nobody is missing. One person alone would open their own rating. */
export function isComplete(
  flat: Flat,
  people: readonly Person[],
  everybody: boolean,
): boolean {
  return everybody && people.length > 1 && flat.votes.length === 0 &&
    people.every((p) => flat.rated.includes(p.principal));
}

/** The mean of the open ratings, or 0 while they are closed. */
export function average(flat: Flat): number {
  const sum = flat.votes.reduce((total, vote) => total + vote.stars, 0);
  return flat.votes.length === 0 ? 0 : sum / flat.votes.length;
}
