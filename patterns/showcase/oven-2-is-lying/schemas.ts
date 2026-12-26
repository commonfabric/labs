/** What the bakery remembers, and who can read each part of it. */

import type {
  AnyOf,
  BlobRef,
  Confidential,
  CurrentPrincipal,
  Default,
  InstanceRef,
  PerSession,
  PerSpace,
  PerUser,
  Principal,
  UserRole,
  Wish,
} from "@commonfabric/pattern-language";

import type { Person, ProfileView } from "./people.ts";

/** Only the bakers of both shifts. */
export type Bakers = readonly [UserRole<"bakers">];

/** The bakers and the people who repair their machines. */
export type BakersAndRepair = readonly [
  AnyOf<readonly [UserRole<"bakers">, UserRole<"repairers">]>,
];

/** The person looking at the page. */
interface Me {
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
}

/** Only the person looking at the page. */
export type Myself = readonly [Me];

/** The bakers, or the person whose tab it is. */
export type BakersOrMe = readonly [
  AnyOf<readonly [UserRole<"bakers">, Me]>,
];

/** The readers of shared pins, or the person whose tab it is. */
export type WorkersOrMe = readonly [
  AnyOf<readonly [UserRole<"bakers">, UserRole<"repairers">, Me]>,
];

// An `author` below is always the sender of the event that wrote the row, and no
// event can name another one. The rows of the invented example have none. The
// type `RepresentsCurrentUser` says the same, but the server refuses to store it
// in a field that may be left out.

/** What every pin in the picture of the room holds. A record type, because a
 * helper cannot take the rows of two collections as one row type. */
export type Pin = {
  /** Distance from the left edge, as a fraction of the picture's width. */
  x: number;
  /** Distance from the top edge, as a fraction of the picture's height. */
  y: number;
  text: string;
  /** The name in the author's profile when they wrote it. */
  by: string;
  /** Who wrote it. Nobody signed in wrote the pins of the invented example. */
  author?: Principal;
  at: number;
  /** How often someone checked it and found it true. */
  confirmations: number;
  confirmedBy: string;
  confirmedAt: number;
  /** Why someone no longer believes it, or nothing. */
  doubt: string;
  doubtedBy: string;
  /** When the repair was shown, or 0. */
  fixedAt: number;
  /** The last change that the next shift should hear about. */
  changedAt: number;
  /** Who made that change here. Nobody needs news of their own. */
  changedBy?: Principal;
};

/** A pin that the repair person cannot read. */
export interface BakerPin extends Pin {}

/** A pin that the repair person can read too. */
export interface SharedPin extends Pin {}

/** What every line in a pin's history holds. */
export type Note = {
  /** The name in this person's profile at that time. */
  who: string;
  /** Who did it, or nobody for a line of the invented example. */
  author?: Principal;
  /** For example "is not sure". */
  did: string;
  words: string;
  at: number;
};

/** History of a pin that only bakers read. */
export interface BakerNote extends Note {
  pin: BakerPin;
}

/** History of a pin that the repair person reads too. */
export interface SharedNote extends Note {
  pin: SharedPin;
}

/** A photo of a repair. It belongs to no pin until its taker closes one. */
export interface BakerPhoto {
  pin?: BakerPin;
  by: Principal;
  name: string;
  file: BlobRef;
}

/** A photo that the repair person can see too. */
export interface SharedPhoto {
  pin?: SharedPin;
  by: Principal;
  name: string;
  file: BlobRef;
}

/** One line on the whiteboard, left at the end of a shift. */
export interface Handover {
  text: string;
  /** The name in the author's profile at that time. */
  by: string;
  /** Who wrote it, or nobody for a line of the invented example. */
  author?: Principal;
  at: number;
}

/** A photo of the real room, hung over the drawing. */
export interface RoomPhoto {
  file: BlobRef;
}

type Tab<T> = PerSession<Confidential<T, Myself>>;

/** The whole room. */
export type State = {
  bakers: Default<Principal[], []>;
  repairers: Default<Principal[], []>;

  /** The profile that the viewer's own home offers. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  people: PerSpace<Default<Person[], []>>;
  roomPhotos: PerSpace<Default<RoomPhoto[], []>>;

  bakerPins: PerSpace<Confidential<Default<BakerPin[], []>, Bakers>>;
  bakerNotes: PerSpace<Confidential<Default<BakerNote[], []>, Bakers>>;
  bakerPhotos: PerSpace<Confidential<Default<BakerPhoto[], []>, Bakers>>;
  whiteboard: PerSpace<Confidential<Default<Handover[], []>, Bakers>>;

  sharedPins: PerSpace<Confidential<Default<SharedPin[], []>, BakersAndRepair>>;
  sharedNotes: PerSpace<
    Confidential<Default<SharedNote[], []>, BakersAndRepair>
  >;
  sharedPhotos: PerSpace<
    Confidential<Default<SharedPhoto[], []>, BakersAndRepair>
  >;

  /** When this person's last shift ended, or 0 before their first. */
  leftAt: PerUser<Default<number, 0>>;

  // The state of one browser tab. What an event reads or overwrites decides who
  // may read all that it writes. So each field below belongs to one of four
  // groups, and an event writes to only one group: a baker's pin, a shared pin,
  // where the tab stands, or the plain fields that others may read.
  // The server sends the empty value of every field to every tab, so each person
  // must be allowed to read their own tab's copy of all of them. That is what
  // the "or me" readers are for.

  /** The baker's pin on the card, and what is being written about it. */
  openBaker: PerSession<Confidential<BakerPin, BakersOrMe> | undefined>;
  bakerStep: PerSession<Confidential<Default<number, 0>, BakersOrMe>>;
  bakerWords: PerSession<Confidential<Default<string, "">, BakersOrMe>>;
  /** When it was opened, as `turn` and a fraction. */
  bakerAt: Tab<Default<number, 0>>;

  /** The shared pin on the card, and what is being written about it. */
  openShared: PerSession<Confidential<SharedPin, WorkersOrMe> | undefined>;
  sharedStep: PerSession<Confidential<Default<number, 0>, WorkersOrMe>>;
  sharedWords: PerSession<Confidential<Default<string, "">, WorkersOrMe>>;
  /** When it was opened, as `turn` and a fraction. */
  sharedAt: Tab<Default<number, 0>>;
  /** How many shared pins this tab has opened. The fractions come from it. */
  sharedCount: PerSession<Confidential<Default<number, 0>, WorkersOrMe>>;

  /** Where this tab stands in the room. See `camera.ts`. */
  alongX: Tab<Default<number, 0.19>>;
  alongY: Tab<Default<number, 0.5>>;
  zoom: Tab<Default<number, 1>>;
  /** Whether the picture glides to its next place. It must not while a
   * finger is moving it. */
  glides: Tab<Default<boolean, true>>;

  /** Whether the clear sheet over the picture feels presses already. */
  feels: PerSession<Default<boolean, false>>;
  /** Whether the page waits for the press again that came before that. */
  asksAgain: PerSession<Default<boolean, false>>;

  /** Which card this tab shows, unless a pin was opened since. */
  front: PerSession<Default<number, 0>>;
  /** Counts the changes of `front`. */
  turn: PerSession<Default<number, 1>>;
  /** The turn in which the cards were last put away. */
  closedAt: PerSession<Default<number, 1>>;

  /** The last place pressed in the picture, and what is being written. */
  draftX: PerSession<Default<number, 0.4>>;
  draftY: PerSession<Default<number, 0.5>>;
  draftShared: PerSession<Default<boolean, false>>;
  words: PerSession<Default<string, "">>;
};
