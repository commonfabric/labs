/** What the bakery writes down about its shop in the station. */

import type {
  BlobRef,
  Confidential,
  Default,
  InstanceRef,
  PerSession,
  PerSpace,
  Principal,
  UserRole,
  Wish,
} from "@commonfabric/pattern-language";

/**
 * What a profile space exports (`patterns/system/profile`). Nothing here reads
 * the picture, but a page that leaves the field out finds no profile.
 */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** The people in the list `owners`. */
export type Owners = readonly [UserRole<"owners">];

/** Someone who works here, by the name in their profile. */
export interface Person {
  principal: Principal;
  name: string;
}

/** One of the eight assumptions that everybody here can read. */
export interface Assumption {
  /** Its place in the sum. See `sum.ts`. */
  slot: number;
  title: string;
  /** Where a person can see whether it is true. */
  place: string;
  value: number;
  /** The value in its own unit, for example "40%". */
  text: string;
  /** How far off the value may be. */
  spread: number;
  /** How far off it may be once somebody has checked it. */
  close: number;
  /** The ends of the slider. */
  low: number;
  high: number;
  /** One step of the slider. */
  unit: number;
  /** How the value is written: as a price, and what goes around the number. */
  cents: boolean;
  before: string;
  after: string;
  /** Whoever can see whether it is true. Only they change it for everybody. */
  holder?: Principal;
  holderName: string;
  /** The day of the last check, or "" while it is the assistant's guess. */
  checked: string;
  /** What the holder counted, while the forecast still uses `value`. */
  counted?: number;
  countedText: string;
  /** How often the holder wrote down a count. */
  noted: Default<number, 0>;
  countedOn: string;
}

/** One of the first twelve weeks, and what the till took in it. */
export interface Week {
  /** Counted from the opening, starting with 1. */
  number: number;
  /** For example "14 to 20 December". */
  dates: string;
  total: number;
  /** How many days of the week the total covers, or 0 for a coming week. */
  days: number;
  note: string;
}

/** A forecast that was in use, for comparison with later ones. */
export interface Forecast {
  /** For example "21 December". */
  day: string;
  /** Who changed it, and what. */
  by: string;
  change: string;
  start: number;
  growth: number;
  near: number;
  drift: number;
}

/** The ninth assumption. Only the owners can read it. */
export interface Pay {
  value: number;
}

/** What the browser needs to compute the forecast while the slider moves. */
export type Bench = {
  cents: boolean;
  before: string;
  after: string;
  /** The value in use. */
  value: number;
  text: string;
  /** What the first week and the growth gain when the value goes up by 1. */
  slope: number;
  tilt: number;
  /** How far a line for the costs moves when the value goes up by 1. */
  lift: number;
  start: number;
  growth: number;
  near: number;
  drift: number;
  floor: number;
  span: number;
  /** The number of changes at that moment. A later change ends the trial. */
  version: number;
};

/** What the browser needs to say something about a week. */
export type Spot = {
  week: number;
  dates: string;
  total: number;
  days: number;
};

export interface State {
  /** Who may read the wages, and with them the profit. */
  owners: Default<Principal[], []>;
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;

  /** The Monday on which the shop opened. */
  opened: PerSpace<Default<number, 0>>;
  people: PerSpace<Default<Person[], []>>;
  assumptions: PerSpace<Default<Assumption[], []>>;
  weeks: PerSpace<Default<Week[], []>>;
  forecasts: PerSpace<Default<Forecast[], []>>;

  /** One row, or none before an owner has written it. */
  pay: PerSpace<Confidential<Default<Pay[], []>, Owners>>;

  /** The week that this tab looks at, or 0 for the last one with sales. */
  week: PerSession<Default<number, 0>>;
  /** The same week on the chart, as CSS. See `marked`. */
  mark: PerSession<Default<string, "">>;

  // What this tab tries out. The browser computes it while the slider moves,
  // from numbers that came with the press on "What if?". The page shows the
  // texts and the CSS as they are, because it would have to ask the server to
  // compute anything.
  slot: PerSession<Default<number, 0>>;
  /** The CSS that opens the card and moves the loaves. */
  look: PerSession<Default<string, "">>;
  status: PerSession<Default<string, "">>;
  tryReading: PerSession<Default<string, "">>;
  tryText: PerSession<Default<string, "">>;
  tryValue: PerSession<Default<number, 0>>;
  /** Where the slider starts. */
  position: PerSession<Default<string, "0">>;
  bench?: PerSession<Bench>;
  /** The week that `tryReading` is about. */
  spot?: PerSession<Spot>;

  /** The earlier forecast that this tab compares with. */
  against?: PerSession<Forecast>;
  /** The till's export while it is being pasted, and what came of it. */
  lines: PerSession<Default<string, "">>;
  payDraft: PerSession<Default<string, "">>;
}
