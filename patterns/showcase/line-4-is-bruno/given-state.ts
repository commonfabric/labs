/** One line in a space of its own, kept by the two people it is about. */

import type {
  BlobRef,
  Default,
  InstanceRef,
  PerSession,
  PerSpace,
  PerUser,
  Principal,
  Wish,
} from "@commonfabric/pattern-language";

import type { Color } from "./colors.ts";
import type { Keeper, ProfileView } from "./people.ts";

export interface GivenStop {
  date: string;
  name: string;
  note: string;
  /** Its date and name when the line was given. Empty for a later stop. */
  origin: string;
  /** Who added a later stop. */
  by?: Principal;
  /** What to say about the closed track before it. */
  closed?: string;
  photo?: BlobRef;
}

/** A stop that was removed, for as long as it can be put back. */
export type RemovedStop = {
  date: string;
  name: string;
  note: string;
  origin: string;
  by?: Principal;
  closed?: string;
};

/** The exports a network uses through its reference to a given line. */
export interface LinePage {
  /** What the line has gained since it was given, for `LaterStops`. */
  laterStops: string;
  laterWords: string;
  /**
   * The first person who opened the line, and the name in their profile, or the
   * name of the line for a person without one.
   */
  keeper?: Principal;
  keeperName: string;
}

/** The exports a person's own network has for the page that made it. */
export interface NetworkPage {
  owner: string;
}

export interface GivenState {
  /** The line as `writeTimetable()` writes it. */
  timetable: Default<string, "">;
  /** The address of an empty network. */
  networkRoot: Default<string, "">;
  /** The profile of whoever looks at the page. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  /** Who opened the line. The person who gave it owns this space instead. */
  keepers: PerSpace<Default<Keeper[], []>>;
  opened: PerSpace<Default<boolean, false>>;
  number: PerSpace<Default<number, 0>>;
  name: PerSpace<Default<string, "">>;
  color: PerSpace<Default<Color, "slate">>;
  year: PerSpace<Default<number, 2026>>;
  giver: PerSpace<Default<string, "">>;
  stops: PerSpace<Default<GivenStop[], []>>;

  /** The network this person began from the line. */
  own?: PerUser<InstanceRef<NetworkPage>>;

  open?: PerSession<GivenStop>;
  removed?: PerUser<RemovedStop>;
  /**
   * The photo of the removed stop. A stored file can be copied to a field of
   * its own, but the runtime refuses it as a part of `removed`.
   */
  removedPhoto?: PerUser<BlobRef>;
  /** The stop after the closed track this person is writing about. */
  closing?: PerSession<GivenStop>;
  newDate: PerSession<Default<string, "">>;
  newName: PerSession<Default<string, "">>;
  /** The name over the map that a person without a profile begins. */
  mapName: PerSession<Default<string, "">>;
}
