/** What the pub shares, and what each browser tab keeps to itself. */

import type {
  Default,
  InstanceRef,
  PerSession,
  PerSpace,
  PerUser,
  Principal,
  Wish,
} from "@commonfabric/pattern-language";

import type {
  Doubt,
  Kind,
  Memory,
  Page,
  ProfileView,
  Regular,
  Remark,
  Shelf,
  Strike,
  Totals,
} from "./schemas.ts";

/** The station's book, the memories, and one tab's place in the chart. */
export interface State {
  /** The measurements. See `Page` for the rule that keeps them hidden. */
  book: PerSpace<Default<Page[], []>>;
  totals: PerSpace<Default<Totals[], []>>;
  remarks: PerSpace<Default<Remark[], []>>;
  shelves: PerSpace<Default<Shelf[], []>>;
  regulars: PerSpace<Default<Regular[], []>>;
  memories: PerSpace<Default<Memory[], []>>;
  doubts: PerSpace<Default<Doubt[], []>>;
  strikes: PerSpace<Default<Strike[], []>>;

  /** Whether the owner has let everyone in. */
  invited: PerSpace<Default<boolean, false>>;

  /** The viewer's own profile, from their home. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  /** The name from that profile, and the year of birth from the guest list. */
  name: PerUser<Default<string, "">>;
  born: PerUser<Default<number, 0>>;
  /**
   * The weeks that a person's memories opened, as places in the book. Only
   * `open` adds to them.
   */
  opened: PerUser<Default<number[], []>>;
  /**
   * An answer about all Christmases or all winters opens the weeks that are in
   * the book at the time. This is their number, or zero without an answer.
   */
  christmases: PerUser<Default<number, 0>>;
  winters: PerUser<Default<number, 0>>;

  /** The week in view. */
  start: PerSession<Default<number, 1978>>;
  week: PerSession<Default<number, 25>>;
  /** Whether the chart shows large cells with numbers. */
  closer: PerSession<Default<boolean, false>>;
  /** What the form asks about. Without a value it is the week in view. */
  asking?: PerSession<Kind>;
  /** The chosen answers before they are written down, if any. */
  warmth?: PerSession<number>;
  snow?: PerSession<number>;
  guess?: PerSession<number>;
  /** The person whose memories the board shows, if only one. */
  person?: PerSession<Principal>;
  /** The measurements in the keeper's text field. */
  paste: PerSession<Default<string, "">>;
}
