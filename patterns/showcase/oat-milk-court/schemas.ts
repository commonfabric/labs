/** What the court remembers: people, cases, sealed lots and votes, and its law. */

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

import type { Archive } from "./archive.ts";

/** Somebody who has sworn in. */
export interface Person {
  principal: RepresentsCurrentUser<Principal>;
  name: AuthoredByCurrentUser<string>;

  /** An owner of the space, who could change the program and never judges. */
  keeper: boolean;
}

/** One small offense and its trial. */
export interface Case {
  number: number;
  title: string;
  charge: string;

  /** What the loser does. */
  stake: string;
  accuser: Person;

  /** Missing if the offender is unknown. */
  accused?: Person;

  /** How many people the lots were drawn from. */
  pool: number;

  /** What the accused says. */
  plea: string;

  /** 1 while the lots are sealed, 2 while the jury sits, 3 when decided. */
  stage: number;
  guilty: boolean;
  tally: string;
  holding: string;
  by: string;

  /** 0 while the stake is owed, 1 when the loser says it is done, 2 when seen. */
  settled: number;

  /** Who said that it is done. Somebody else has to have seen it. */
  payer?: Person;
}

/**
 * The jury of a case, which no view names before somebody else than the
 * accuser has broken the seal.
 */
export interface Lot {
  trial: Case;
  first: Person;
  second: Person;
  third: Person;
}

/** A place on a jury, visible to everybody. */
export interface Seat {
  trial: Case;
  juror: Person;
  place: number;
  voted: boolean;
}

/** A vote in its envelope. No view and no verb gives one out. */
export interface Ballot {
  trial: Case;
  juror: Person;
  place: number;
  guilty: boolean;
  because: string;
}

/** The copy of a vote that is made when the envelopes are opened. */
export interface Opinion {
  trial: Case;
  name: string;
  place: number;
  guilty: boolean;
  because: string;
}

/** A decided case as the law book prints it. */
export interface Rule {
  /** The office, or an empty text for this court. */
  from: string;

  /** The number of the case in this court, or zero. */
  number: number;
  year: string;
  title: string;
  charge: string;
  guilty: boolean;
  tally: string;
  holding: string;

  /** The juror whose words became the rule. */
  by: string;
  outcome: string;
  cites: string;

  /** Later cases that cited this one and ended the same way. */
  followed: number;

  /** Later cases that cited this one and ended the other way. */
  doubted: number;
}

/** The accuser says that an earlier case settles this one. */
export interface Citation {
  trial: Case;
  rule: Rule;
}

/** A rule that somebody wants to cite in the case they are writing. */
export interface Cited {
  rule: Rule;
}

/** What a public profile space exports (`patterns/system/profile`). */
interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Everything the court keeps, and for whom. */
export type Court = {
  people: PerSpace<Default<Person[], []>>;
  cases: PerSpace<Default<Case[], []>>;
  lots: PerSpace<Default<Lot[], []>>;
  seats: PerSpace<Default<Seat[], []>>;
  ballots: PerSpace<Default<Ballot[], []>>;
  opinions: PerSpace<Default<Opinion[], []>>;
  book: PerSpace<Default<Rule[], Archive>>;
  citations: PerSpace<Default<Citation[], []>>;

  /** The accusation that a person is writing. */
  filing: PerUser<Default<boolean, false>>;
  charge: PerUser<Default<string, "">>;
  stake: PerUser<Default<string, "">>;
  suspect?: PerUser<Person>;
  cited: PerUser<Default<Cited[], []>>;

  /** The words that a juror or the accused is writing. */
  because: PerUser<Default<string, "">>;
  plea: PerUser<Default<string, "">>;

  /** The case that this tab shows, or zero for the one that needs its reader. */
  chosen: PerSession<Default<number, 0>>;

  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
};
