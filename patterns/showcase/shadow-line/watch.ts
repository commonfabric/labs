/** What the watchers keep, and what they can do. */

import {
  type BlobRef,
  type Default,
  handler,
  type InstanceRef,
  type PerSession,
  type PerSpace,
  type Principal,
  principalOf,
  type RequiresOwner,
  type Wish,
} from "@commonfabric/pattern-language";

import { ECLIPSE_DAY, FIRST, LAST, towns } from "./path.ts";
import { rehearsed } from "./rehearsal.ts";

/**
 * What a public profile space exports (`patterns/system/profile`). It has to
 * name every field, also the picture, which nobody reads here.
 */
export interface ProfileView {
  profile?: { principal: Principal; displayName: string; picture?: BlobRef };
}

/** Somebody on the path. Times are seconds since midnight UTC. */
export interface Watcher {
  /** Who pressed. The invented watchers of the rehearsal have nobody. */
  readonly by?: Principal;
  readonly name: string;
  town: string;
  /** Kilometers along the path, which is also the order in the strip. */
  km: number;
  /** Hours that the clocks there are ahead of UTC. */
  ahead: number;
  /** When it should get dark there, and light again. */
  due: number;
  back: number;
  /** When this person saw it get dark and light again, or 0. */
  dark: number;
  light: number;
  cloud: boolean;
  words: string;
  /** The server's second of the last press. The strip shows that one at once. */
  pressed: number;
}

export interface State {
  watchers: PerSpace<Default<Watcher[], []>>;
  /** The moment that the rehearsal shows, or moves to. */
  clock: PerSpace<Default<number, 36200>>;
  /** The moment it moves from, when that began, and how many seconds it takes. */
  from: PerSpace<Default<number, 36200>>;
  began: PerSpace<Default<number, 0>>;
  over: PerSpace<Default<number, 0>>;
  /** The profile of the viewer, found through their home. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  /** The watcher that this tab has picked in the strip. */
  picked?: PerSession<Watcher>;
  /** The town that the viewer is choosing. */
  town: PerSession<Default<string, "Cádiz">>;
  line: PerSession<Default<string, "">>;
}

type Clock = Pick<State, "clock" | "from" | "began" | "over">;

/** The second of the day at which somebody presses. */
function moment(s: Clock, time: number, utcDay: number): number {
  if (utcDay === ECLIPSE_DAY) return time % 86400;
  if (s.over === 0 || time >= s.began + s.over) return s.clock;
  return Math.round(s.from + (s.clock - s.from) * (time - s.began) / s.over);
}

/** Puts the invented watchers on the path. */
export const open = handler<RequiresOwner<void>, Pick<State, "watchers">>(
  (_, s) => {
    if (s.watchers.length > 0) throw new Error("The watchers are here.");
    for (const one of rehearsed()) {
      const town = towns().find((t) => t.name === one.town);
      if (town !== undefined) {
        s.watchers.push({
          by: undefined,
          name: one.name,
          town: town.name,
          km: town.km,
          ahead: town.ahead,
          due: town.dark,
          back: town.light,
          dark: town.dark + one.late,
          light: town.light + one.slow,
          cloud: one.cloud,
          words: one.words,
          pressed: 0,
        });
      }
    }
  },
);

/**
 * Adds ten invented watchers between the towns. Several calls make a crowd, to
 * see how the page copes with hundreds.
 */
export const crowd = handler<
  RequiresOwner<{ from: number }>,
  Pick<State, "watchers">
>(({ from }, s) => {
  for (const k of [0, 1, 2, 3, 4, 5, 6, 7, 8, 9]) {
    const n = from + k;
    const km = (n * 389) % 6232;
    // About 3,500 km/h on the whole path.
    const dark = 31500 + Math.round(km * 1.28);
    s.watchers.push({
      by: undefined,
      name: `Watcher ${n}`,
      town: `kilometer ${km}`,
      km,
      ahead: 2,
      due: dark,
      back: dark + 300,
      dark,
      light: dark + 300,
      cloud: n % 11 === 0,
      words: "",
      pressed: 0,
    });
  }
});

export const setTown = handler<{ value: string }, Pick<State, "town">>(
  ({ value }, s) => {
    s.town = value;
  },
);

/** Takes a place on the path. A second time, it moves the sender there. */
export const stand = handler<
  { town: string },
  Pick<State, "watchers" | "profile">
>((e, s, { issuer }) => {
  const town = towns().find((t) => t.name === e.town);
  if (town === undefined) throw new Error("Choose a town on the path.");
  const mine = s.watchers.find((w) => w.by === issuer);
  if (mine !== undefined) {
    mine.town = town.name;
    mine.km = town.km;
    mine.ahead = town.ahead;
    mine.due = town.dark;
    mine.back = town.light;
    mine.dark = 0;
    mine.light = 0;
    return;
  }
  const card = s.profile?.profile;
  s.watchers.push({
    by: issuer,
    name: card !== undefined &&
        principalOf(card.principal, "represents-principal") === issuer
      ? card.displayName.trim().slice(0, 40)
      : "Somebody",
    town: town.name,
    km: town.km,
    ahead: town.ahead,
    due: town.dark,
    back: town.light,
    dark: 0,
    light: 0,
    cloud: false,
    words: "",
    pressed: 0,
  });
});

/** The shadow has reached the sender. */
export const dark = handler<void, Pick<State, "watchers"> & Clock>(
  (_, s, { issuer, time, utcDay }) => {
    const at = moment(s, time, utcDay);
    const mine = s.watchers.find((w) => w.by === issuer);
    if (mine === undefined) throw new Error("Take a place on the path first.");
    if (mine.dark !== 0) return;
    mine.dark = at;
    mine.pressed = time;
  },
);

/** The sun is back. */
export const light = handler<void, Pick<State, "watchers"> & Clock>(
  (_, s, { issuer, time, utcDay }) => {
    const at = moment(s, time, utcDay);
    const mine = s.watchers.find((w) => w.by === issuer);
    if (mine === undefined || mine.dark === 0) {
      throw new Error("It has to get dark first.");
    }
    if (mine.light !== 0) return;
    mine.light = Math.max(at, mine.dark + 1);
    mine.pressed = time;
  },
);

/** Moves the sender's two times, for a press that came late. */
export const correct = handler<{ seconds: number }, Pick<State, "watchers">>(
  ({ seconds }, s, { issuer }) => {
    const mine = s.watchers.find((w) => w.by === issuer);
    if (mine === undefined || mine.dark === 0) return;
    mine.dark = mine.dark + seconds;
    if (mine.light !== 0) mine.light = mine.light + seconds;
  },
);

/** Takes the sender's times back. */
export const again = handler<void, Pick<State, "watchers">>(
  (_, s, { issuer }) => {
    const mine = s.watchers.find((w) => w.by === issuer);
    if (mine === undefined) return;
    mine.dark = 0;
    mine.light = 0;
  },
);

export const clouds = handler<void, Pick<State, "watchers">>(
  (_, s, { issuer }) => {
    const mine = s.watchers.find((w) => w.by === issuer);
    if (mine !== undefined) mine.cloud = !mine.cloud;
  },
);

export const setLine = handler<{ value: string }, Pick<State, "line">>(
  ({ value }, s) => {
    s.line = value;
  },
);

/** Adds the sender's one line to the record. */
export const say = handler<{ words: string }, Pick<State, "watchers" | "line">>(
  ({ words }, s, { issuer }) => {
    const mine = s.watchers.find((w) => w.by === issuer);
    if (mine === undefined) throw new Error("Take a place on the path first.");
    mine.words = words.trim().slice(0, 120);
    s.line = "";
  },
);

/**
 * Moves the rehearsal for everybody to the second `to`. Each open page moves
 * there by itself in `over` seconds, or jumps there at once for 0. A passage
 * always goes forward from what the pages show.
 */
export const move = handler<{ to: number; over: number }, Clock>(
  ({ to, over }, s, { time, utcDay }) => {
    const now = moment(s, time, utcDay);
    s.from = now;
    s.clock = within(to);
    s.began = time;
    s.over = to <= now ? 0 : Math.min(600, Math.max(0, over));
  },
);

/** Stops the passage where it is. */
export const halt = handler<void, Clock>((_, s, { time, utcDay }) => {
  const now = moment(s, time, utcDay);
  s.from = now;
  s.clock = now;
  s.over = 0;
});

export function within(second: number): number {
  return Math.min(LAST, Math.max(FIRST, Math.round(second)));
}

/** Shows one watcher's sky and words in this tab. */
export const pick = handler<{ watcher: Watcher }, Pick<State, "picked">>(
  ({ watcher }, s) => {
    s.picked = watcher;
  },
);
