/** What the shop remembers: drawings, customers, sales and complaints. */

import type {
  AuthoredByCurrentUser,
  BlobRef,
  Default,
  InstanceRef,
  PerSession,
  PerSpace,
  PerUser,
  Principal,
  RepresentsCurrentUser,
  Wish,
} from "@commonfabric/pattern-language";

import type { Samples } from "./samples.ts";

/** Something that Mika drew and sells. */
export interface Thing {
  /** The crayon drawing, in the form of `writePicture()` in `crayon.mts`. */
  picture: string;

  /** One to six coins. */
  price: number;

  /** One to twelve on the shelf of the shop, or zero in Mika's tray. */
  place: number;

  /** What Mika says it is, written down by somebody who can write. */
  called: string;

  /** The name of the customer who wrote it down. */
  calledBy: string;

  /** The UTC day on which it was drawn, or zero for a sample. */
  day: number;
}

/** A relative who has come in. */
export interface Customer {
  /** The portrait that Mika drew, or nothing yet. */
  picture: string;
  principal: RepresentsCurrentUser<Principal>;
  name: AuthoredByCurrentUser<string>;
  coins: number;

  /** The UTC day on which the last pocket money was collected. */
  collected: number;
}

/** A thing belongs to the buyer for as long as this row exists. */
export interface Sale {
  thing: Thing;
  buyer: Customer;

  /** What the buyer told Mika. */
  said: string;

  /** Whether Mika has waved, which also puts the coins into his jar. */
  thanked: boolean;

  /**
   * Grows from sale to sale. Mika serves in this order, because the buyer can
   * change the order of the rows on a shelf.
   */
  arrived: Default<number, 0>;
}

/** A thing that came back, with the reason. */
export interface Return {
  thing: Thing;
  by: Customer;

  /** One to six, in the order of the complaint pictures. */
  problem: number;
  words: string;

  /** Whether the thing has gone back on the shelf since. */
  mended: boolean;
}

/**
 * One of the twelve compartments of the shelf. They are rows because a view can
 * look up things for each row, but not for each number in a list of its own.
 */
export interface Compartment {
  place: number;
}

/** The one person who draws, sells and opens the door. */
export interface Keeper {
  principal: RepresentsCurrentUser<Principal>;
}

/** What a public profile space exports (`patterns/system/profile`). */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

export interface Shop {
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  /** Holds at most one row. */
  keepers: PerSpace<Default<Keeper[], []>>;
  open: PerSpace<Default<boolean, true>>;
  things: PerSpace<Default<Thing[], Samples>>;
  compartments: PerSpace<
    Default<Compartment[], [
      { place: 1 },
      { place: 2 },
      { place: 3 },
      { place: 4 },
      { place: 5 },
      { place: 6 },
      { place: 7 },
      { place: 8 },
      { place: 9 },
      { place: 10 },
      { place: 11 },
      { place: 12 },
    ]>
  >;
  customers: PerSpace<Default<Customer[], []>>;
  sales: PerSpace<Default<Sale[], []>>;
  returns: PerSpace<Default<Return[], []>>;

  /** The new drawing on the desk, in the form of `writePicture()`. */
  paper: PerUser<Default<string, "">>;

  /** A returned thing or a portrait on the desk, on a sheet of its own. */
  mending?: PerUser<Thing>;
  sitter?: PerUser<Customer>;
  sheet: PerUser<Default<string, "">>;
  price: PerUser<Default<number, 2>>;

  /** Whether this tab shows the desk. */
  drawing: PerSession<Default<boolean, false>>;
  ink: PerSession<Default<string, "#333">>;
  spread: PerSession<Default<number, 0.5>>;
  undone: PerSession<Default<number, 0>>;

  /** The thing that Mika holds, or that a customer looks at. */
  held?: PerSession<Thing>;

  /** The purchase that its owner drags along the shelf. */
  lifted?: PerSession<Sale>;

  /** The purchase that the customer wants to give back. */
  complaint?: PerSession<Sale>;
}
