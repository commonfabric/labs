/** What the page stores, and every way to change it. */

import {
  type Default,
  handler,
  type PerSession,
  type PerUser,
  type Principal,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import type { People, Person } from "../../people.ts";
import { example, LONGEST, POINTS, pointsIn, rentIn } from "./advert.ts";
import { type Flat, isComplete, type Vote } from "./flat.ts";

/**
 * A closed rating. No label protects it. It stays closed because the page, the
 * outputs and the handlers behind the buttons never read the list `sealed`. The
 * server can send a browser the rows that the handler of a button looks up, so
 * that rule is about handlers too. Only `open()` reads the list.
 */
interface Sealed {
  flat: Flat;
  by: Principal;
  stars: number;
}

export interface State extends People {
  /** Nothing opens before somebody has said that all friends have joined. */
  everybody: Default<boolean, false>;

  flats: Default<Flat[], []>;
  sealed: Default<Sealed[], []>;

  /**
   * Another number after each event that can complete the ratings of a flat.
   * `main.tsx` says why. A counter would come to a number that it has had before
   * if an owner takes the space back with History.
   */
  change: Default<number, 0>;
  currency: Default<string, "€">;

  /** The advertisement that this person has pasted. */
  text: PerUser<Default<string, "">>;

  /** The text that the model got. Without one there is no request. */
  asked?: PerUser<string>;

  /** Counts the questions, so that the same text can be read again. */
  attempt: PerUser<Default<number, 0>>;

  /** What this person has corrected. Absent as long as they have not. */
  address?: PerUser<string>;
  rent?: PerUser<string>;
  good?: PerUser<string>;
  bad?: PerUser<string>;

  /** The person about whom this tab asks whether to go on without them. */
  leaving: PerSession<Person | undefined>;
}

/**
 * So many flats fit. A page that has too much to do is refused as a whole, and
 * then nobody can remove a flat. With eight friends, 200 flats still opened.
 */
const FULL = 150;

/** Throws unless the sender has joined. */
function checkJoined(people: readonly Person[], sender: Principal): void {
  if (!people.some((p) => p.principal === sender)) {
    throw new Error("Join the hunt first.");
  }
}

/**
 * Puts a rating away. This adds to `sealed` and looks nothing up there, so a
 * second rating of the same person becomes a second row. The last one counts.
 */
export const rate = handler<{ flat: Flat; stars: number }, State>(
  ({ flat, stars }, s, { issuer, random }) => {
    checkJoined(s.people, issuer);
    if (!Number.isInteger(stars) || stars < 1 || stars > 5) {
      throw new Error("Give 1 to 5.");
    }
    if (flat.votes.length > 0) {
      throw new Error("The ratings of this flat are open already.");
    }
    s.sealed.push({ flat, by: issuer, stars });
    flat.mine = stars;
    if (!flat.rated.includes(issuer)) flat.rated = [...flat.rated, issuer];
    s.change = random();
  },
);

/**
 * Opens the ratings of a flat. No button sends this event. `once` does, as the
 * person who installed the page. A friend cannot send it with a command. Then
 * they could also undo it, and the ratings would close again after they have
 * read them. An owner can send it too early, so it checks that nobody is missing.
 */
export const open = handler<RequiresOwner<{ flat: Flat }>, State>(
  ({ flat }, s) => {
    if (!isComplete(flat, s.people, s.everybody)) return;
    const closed = s.sealed.filter((r) => r.flat === flat);
    const votes: Vote[] = [];
    for (const person of s.people) {
      const last = closed.filter((r) => r.by === person.principal).at(-1);
      if (last === undefined) {
        // Somebody took their rating back with `cf undo`. Ask them again.
        flat.rated = flat.rated.filter((by) => by !== person.principal);
        return;
      }
      votes.push({ by: last.by, name: person.name, stars: last.stars });
    }
    flat.votes = votes;
    for (const rating of closed) s.sealed.remove(rating);
  },
);

/**
 * Everybody rates again, for example after a visit or when somebody has joined.
 * The old ratings stay on the page, because everybody has seen them.
 */
export const startAgain = handler<{ flat: Flat }, State>(
  ({ flat }, s, { issuer }) => {
    checkJoined(s.people, issuer);
    // Two people may press at once. The second finds the new round.
    if (flat.votes.length === 0) return;
    flat.before = flat.votes;
    flat.votes = [];
    flat.rated = [];
  },
);

export const allHere = handler<void, State>((_, s, { issuer, random }) => {
  checkJoined(s.people, issuer);
  if (s.people.length < 2) throw new Error("Wait for a second person.");
  s.everybody = true;
  s.change = random();
});

export const askLeaving = handler<{ person: Person }, State>(
  ({ person }, s) => {
    s.leaving = person;
  },
);

export const stay = handler<void, State>((_, s) => {
  s.leaving = undefined;
});

/** Somebody who joins again is waited for again, and their ratings count. */
export const leave = handler<void, State>((_, s, { issuer, random }) => {
  const me = s.people.find((p) => p.principal === issuer);
  if (me !== undefined) s.people.remove(me);
  s.change = random();
});

/** For somebody who does not rate any more and does not leave either. */
export const goOnWithout = handler<RequiresOwner<{ person: Person }>, State>(
  ({ person }, s, { random }) => {
    s.people.remove(person);
    s.change = random();
  },
);

/** The event says what `gone` becomes, so two people who press agree. */
export const setGone = handler<{ flat: Flat; gone: boolean }, State>(
  ({ flat, gone }, s, { issuer }) => {
    checkJoined(s.people, issuer);
    flat.gone = gone;
  },
);

/** The page offers this only for a flat that is gone, so it takes two steps. */
export const removeFlat = handler<{ flat: Flat }, State>(
  ({ flat }, s, { issuer }) => {
    checkJoined(s.people, issuer);
    if (!flat.gone) throw new Error("First say that this flat is gone.");
    s.flats.remove(flat);
  },
);

type Typed = { detail: { value: string } };

/** A page with too long a text could not be opened any more. */
export const paste = handler<Typed, State>((e, s) => {
  s.text = e.detail.value.slice(0, LONGEST);
});

export const tryExample = handler<void, State>((_, s) => {
  s.text = example();
});

export const read = handler<void, State>((_, s, { issuer }) => {
  checkJoined(s.people, issuer);
  if (s.text.trim() === "") throw new Error("Paste an advertisement first.");
  s.address = undefined;
  s.rent = undefined;
  s.good = undefined;
  s.bad = undefined;
  s.asked = s.text;
  s.attempt += 1;
});

export const discard = handler<void, State>((_, s) => {
  s.asked = undefined;
});

export const setAddress = handler<Typed, State>((e, s) => {
  s.address = e.detail.value.slice(0, 200);
});
export const setRent = handler<Typed, State>((e, s) => {
  s.rent = e.detail.value.slice(0, 40);
});
export const setGood = handler<Typed, State>((e, s) => {
  s.good = e.detail.value.slice(0, 1000);
});
export const setBad = handler<Typed, State>((e, s) => {
  s.bad = e.detail.value.slice(0, 1000);
});

/**
 * The press sends the four fields as the page showed them, so an answer that
 * arrives at the same moment changes nothing. What the person has typed is stored
 * already, and the page may not show its last letters yet. So that comes first.
 */
export const save = handler<
  { address: string; rent: string; good: string; bad: string },
  State
>((e, s, { issuer }) => {
  checkJoined(s.people, issuer);
  // After a second press, or in another tab, the flat may be in already.
  if (s.asked === undefined) throw new Error("This flat is saved already.");
  if (s.flats.length >= FULL) {
    throw new Error("This list is full. Remove a flat that is gone.");
  }
  const address = (s.address ?? e.address).replace(/\s+/g, " ").trim();
  if (address === "") throw new Error("Where is the flat?");
  if (address.length > 120) throw new Error("Use a shorter address.");
  const same = address.toLowerCase();
  if (s.flats.some((f) => !f.gone && f.address.toLowerCase() === same)) {
    throw new Error("This address is on the list. Add the floor.");
  }
  const typed = s.rent ?? e.rent;
  const rent = rentIn(typed);
  if (rent === undefined && typed.trim() !== "") {
    throw new Error("Write the rent as one whole number, such as 1,480.");
  }
  const good = pointsIn(s.good ?? e.good);
  const bad = pointsIn(s.bad ?? e.bad);
  if (good.length > POINTS || bad.length > POINTS) {
    throw new Error("Keep at most six points on each side.");
  }
  if ([...good, ...bad].some((point) => point.length > 100)) {
    throw new Error("Make the points shorter.");
  }
  s.flats.push({
    address,
    rent,
    good,
    bad,
    advert: s.asked,
    gone: false,
    rated: [],
    votes: [],
    before: [],
  });
  s.asked = undefined;
  s.text = "";
});
