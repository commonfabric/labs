/** The rows that people enter. Each one has the person who entered it. */

import type { Principal } from "@commonfabric/pattern-language";
import { nameOf, type Person } from "../../people.ts";

/** One time that somebody fed the cat, in seconds since 1970. */
export interface Feeding {
  by: Principal;
  at: number;
}

export interface Weight {
  by: Principal;

  /** In the form "2027-01-23". */
  day: string;
  grams: number;
}

export interface Visit {
  by: Principal;
  day: string;
  reason: string;

  /** Empty if the visit was for something else. */
  vaccine: string;

  /** When the vet wants to see the cat again for this vaccination. */
  next?: string;
}

export type Part = "food" | "places" | "calls";

/** One line on the sheet for the neighbor. */
export interface Line {
  by: Principal;
  part: Part;
  text: string;
}

/** Somebody who has left the page has no name here any more. */
export function who(people: readonly Person[], by: Principal): string {
  const person = people.find((p) => p.principal === by);
  return person === undefined ? "Somebody who left" : nameOf(person);
}
