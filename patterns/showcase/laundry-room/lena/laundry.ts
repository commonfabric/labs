/**
 * What Lena's line needs from a laundry board. Each record named here has to
 * match the board's in every field.
 */

import type { BlobRef, Verb } from "@commonfabric/pattern-language";

export type Part = "morning" | "midday" | "afternoon" | "evening";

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
  room: {
    flats: { number: number; name: string }[];
    machines: { number: number; name: string; load: number }[];
  };
  finish: Verb<Place>;
}
