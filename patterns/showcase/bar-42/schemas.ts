/** What the score of a choir remembers. */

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

/**
 * Where a singer has trouble. No export gives one out, and a view shows it only
 * to the singer and to the conductor.
 */
export interface Mark {
  singer: RepresentsCurrentUser<Principal>;
  name: AuthoredByCurrentUser<string>;
  bar: number;
  voice: number;
  words: string;

  /** What the conductor writes back, for the singer alone. */
  reply: string;

  /** Belongs to an invented singer, who fills the page of a new choir. */
  sample: boolean;
}

/** One bar of the piece, for the strip of boxes. */
export interface Bar {
  number: number;
}

/** Bars that the choir sings at the next rehearsal. */
export interface Stretch {
  from: number;
  to: number;
}

/** What a public profile space exports (`patterns/system/profile`). */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

export interface Choir {
  bars: PerSpace<Default<Bar[], []>>;
  marks: PerSpace<Default<Mark[], []>>;
  plan: PerSpace<Default<Stretch[], []>>;
  /** The day of the next rehearsal, counted from the start of 1970. */
  day: PerSpace<Default<number, 0>>;

  /** The conductor's name, from the profile of whoever keeps the score. */
  conductor: PerSpace<Default<string, "">>;

  /** The bar that the conductor shows to everybody, or zero. */
  now: PerSpace<Default<number, 0>>;

  /** How often the conductor has tapped a bar. */
  taps: PerSpace<Default<number, 0>>;

  /** 1 to 5 from the sopranos down, or zero before somebody has chosen. */
  voice: PerUser<Default<number, 0>>;

  /** The singer's name, from the profile or as they wrote it. */
  signature: PerUser<Default<string, "">>;

  /** The first bar that somebody turned to, and after how many taps. */
  turned: PerSession<Default<number, 0>>;
  turnedAt: PerSession<Default<number, 0>>;

  chosen: PerSession<Default<number, 0>>;

  words: PerSession<Default<string, "">>;
  answer: PerSession<Default<string, "">>;

  /** What a press on a bar does: 0 looks, 1 plans, 2 shows it to everybody. */
  mode: PerSession<Default<number, 0>>;

  /** The first bar of a stretch whose last bar is not chosen yet. */
  start: PerSession<Default<number, 0>>;

  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
}
