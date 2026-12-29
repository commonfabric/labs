/**
 * What Zofia's view needs from a laundry board. A board may offer more outputs
 * and verbs than these. Each record named here has to match the board's in
 * every field.
 */

import type { BlobRef, Verb } from "@commonfabric/pattern-language";

import type { Part } from "./words.ts";

export type Place = { day: number; part: Part; machine: number };

export interface Laundry {
  today: number;
  myFlat: number;

  /** Who the board says is looking, and whether they wait to be let in. */
  me: { flat: number; waiting: boolean; name: string; picture?: BlobRef };
  bookings: {
    washes: {
      flat: number;
      name: string;
      machine: number;
      day: number;
      ahead: number;
      part: Part;
      from: number;
      until: number;
      weekly: boolean;
    }[];
  };
  calendar: {
    places: {
      day: number;
      part: Part;
      from: number;
      until: number;
      machine: number;
      flat: number;
      name: string;
    }[];
  };
  finished: {
    washes: { flat: number; name: string; part: Part; machine: number }[];
  };
  settle: Verb<{ flat: number }>;
  moveOut: Verb<void>;
  book: Verb<Place>;
  finish: Verb<Place>;
  move: Verb<{ from: Place; to: Place }>;
}
