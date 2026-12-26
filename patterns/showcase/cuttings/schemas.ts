/** What the page of a plant keeps, and what relatives read of it. */

import type {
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

/** What a plant reads on the page of one of its cuttings. */
export interface Daughter {
  path: string;

  /** The record of that plant and of everything that was cut from it. */
  branch: string;
}

/** What a cutting reads on the page of the plant it was taken from. */
export interface Mother {
  path: string;

  /**
   * The records of the whole family, except for the cutting at that place and
   * what was cut from it. A plant reads the one that leaves itself out.
   */
  except1: string;
  except2: string;
  except3: string;
  except4: string;
  except5: string;
  except6: string;
  except7: string;
  except8: string;
}

/** A cutting that the owner took. It says nothing about who has it. */
export interface Cut {
  place: number;
  on: string;

  /** The page of the new plant, once the owner has recognized it. */
  page?: InstanceRef<Daughter>;
}

/** Somebody made a page and says that it is one of these cuttings. */
export interface Claim {
  cut: Cut;
  by: RepresentsCurrentUser<Principal>;
  page: InstanceRef<Daughter>;

  /** Whether the owner has recognized the page. */
  known: boolean;
}

/**
 * A visitor would like a cutting. Everybody can read this row. It is removed
 * when the visitor has made a page for a cutting, or when theirs did not root.
 */
export interface Ask {
  by: RepresentsCurrentUser<Principal>;
  answered: boolean;
}

/** What the visitor wrote. Only the owner's view gives out these rows. */
export interface Letter {
  from: Principal;
  name: string;
  words: string;
  answered: boolean;
}

/** To whom a cutting went. Only the owner can read this. */
export interface Note {
  cut: Cut;
  to: string;

  /** The key of the visitor, if they asked for it on the page. */
  from?: Principal;
}

/**
 * A place in the drawing. The compiler repeats the template of a list that is
 * written in the program for each of its items. It compiles the template of a
 * stored list once, so the places are rows.
 */
export interface Place {
  n: number;
}

type Places = [
  { n: 0 },
  { n: 1 },
  { n: 2 },
  { n: 3 },
  { n: 4 },
  { n: 5 },
  { n: 6 },
  { n: 7 },
  { n: 8 },
  { n: 9 },
  { n: 10 },
  { n: 11 },
  { n: 12 },
  { n: 13 },
  { n: 14 },
  { n: 15 },
  { n: 16 },
  { n: 17 },
  { n: 18 },
  { n: 19 },
  { n: 20 },
  { n: 21 },
  { n: 22 },
  { n: 23 },
  { n: 24 },
  { n: 25 },
  { n: 26 },
  { n: 27 },
  { n: 28 },
  { n: 29 },
  { n: 30 },
  { n: 31 },
];

/** What a public profile space exports (`patterns/system/profile`). */
interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

export type Plant = {
  /** The way here from the first plant, such as "51". */
  path: PerSpace<Default<string, "">>;
  started: PerSpace<Default<string, "">>;
  ended: PerSpace<Default<string, "">>;

  /** What the owner shows. The first two stay empty if it is not enough. */
  level: PerSpace<Default<number, 0>>;
  name: PerSpace<Default<string, "">>;
  town: PerSpace<Default<string, "">>;
  pot: PerSpace<Default<number, 0>>;
  blooms: PerSpace<Default<boolean, false>>;
  advice: PerSpace<Default<string, "">>;
  gives: PerSpace<Default<boolean, false>>;
  pest: PerSpace<Default<string, "">>;
  since: PerSpace<Default<string, "">>;

  mother?: PerSpace<InstanceRef<Mother>>;

  /** The records of the ancestors on the day of the cutting. */
  tag: PerSpace<Default<string, "">>;

  /** The address of a plant that has this program. */
  seed: PerSpace<Default<string, "">>;

  /**
   * The identifiers of `path`, `started`, `tag`, `seed` and `ids` in the
   * installed program, with commas between them. The control that makes a page
   * names an input by its identifier.
   */
  ids: PerSpace<Default<string, "">>;

  places: PerSpace<Default<Place[], Places>>;
  cuts: PerSpace<Default<Cut[], []>>;
  claims: PerSpace<Default<Claim[], []>>;
  asks: PerSpace<Default<Ask[], []>>;
  letters: PerSpace<Default<Letter[], []>>;

  /** What the owner wrote, whether or not anybody else may see it. */
  myName: PerUser<Default<string, "">>;
  myTown: PerUser<Default<string, "">>;
  myPot: PerUser<Default<number, 0>>;
  myAdvice: PerUser<Default<string, "">>;
  notes: PerUser<Default<Note[], []>>;

  /** What a visitor is about to write to the owner. */
  words: PerUser<Default<string, "">>;
  signed: PerUser<Default<boolean, false>>;

  /** What this tab shows. */
  chosen: PerSession<Default<string, "?">>;
  cutting: PerSession<Default<number, 0>>;
  pestDraft: PerSession<Default<string, "">>;
  settling: PerSession<Default<boolean, false>>;

  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
};
