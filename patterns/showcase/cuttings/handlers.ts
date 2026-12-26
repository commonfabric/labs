/** Everything that the owner of a plant and its visitors can do. */

import {
  handler,
  type InstanceRef,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import { earlier, monthOf } from "./dates.ts";
import { DEPTH, LEVELS, PLACES, POTS, within } from "./record.ts";
import type { Claim, Cut, Daughter, Letter, Mother, Plant } from "./schemas.ts";

type Typed = { detail: { value: string } };

/** Selects a plant in the drawing. */
export const look = handler<{ path: string }, Pick<Plant, "chosen">>(
  ({ path }, state) => {
    state.chosen = path;
  },
);

/** Selects a cutting, so that a visitor can make a page for it. */
export const take = handler<{ place: number }, Pick<Plant, "cutting">>(
  ({ place }, state) => {
    state.cutting = place;
  },
);

/** Follows a link that ends in `#cutting=5`. */
export const follow = handler<Typed, Pick<Plant, "cutting">>(
  ({ detail }, state) => {
    const place = Number(detail.value);
    state.cutting = Number.isInteger(place) && place > 0 ? place : 0;
  },
);

export const writeName = handler<Typed, Pick<Plant, "myName">>(
  ({ detail }, state) => {
    state.myName = detail.value;
  },
);
export const writeTown = handler<Typed, Pick<Plant, "myTown">>(
  ({ detail }, state) => {
    state.myTown = detail.value;
  },
);
export const writeAdvice = handler<Typed, Pick<Plant, "myAdvice">>(
  ({ detail }, state) => {
    state.myAdvice = detail.value;
  },
);
export const writeWords = handler<Typed, Pick<Plant, "words">>(
  ({ detail }, state) => {
    state.words = detail.value;
  },
);
export const choosePot = handler<{ pot: number }, Pick<Plant, "myPot">>(
  ({ pot }, state) => {
    if (!within(pot, POTS)) throw new Error("There is no such pot.");
    state.myPot = pot;
  },
);
export const reopen = handler<{ settling: boolean }, Pick<Plant, "settling">>(
  ({ settling }, state) => {
    state.settling = settling;
  },
);

/**
 * Decides what relatives see. The owner's own copy keeps everything. The
 * fields that others can read hold only what this level allows. `person` is
 * the name in the owner's profile. Without one, the name is what they wrote.
 */
export const settle = handler<
  RequiresOwner<{ level: number; person: string }>,
  Pick<
    Plant,
    | "level"
    | "name"
    | "town"
    | "pot"
    | "blooms"
    | "myName"
    | "myTown"
    | "myPot"
    | "signed"
    | "settling"
  >
>(({ level, person }, state) => {
  if (!within(level, LEVELS)) throw new Error("There is no such level.");
  const who = (person === "" ? state.myName : person).trim().slice(0, 24);
  const where = state.myTown.trim().slice(0, 18);
  if (level === 2 && who === "") throw new Error("Write your name first.");
  if (level > 0 && where === "") throw new Error("Write the town first.");
  state.level = level;
  state.name = level === 2 ? who : "";
  state.town = level > 0 ? where : "";
  state.pot = level === 2 ? Math.floor(state.myPot) : 0;
  if (level < 2) state.blooms = false;
  state.signed = true;
  state.settling = false;
});

/** Shows the owner's advice to the whole family, or takes it back. */
export const pass = handler<
  RequiresOwner<{ down: boolean }>,
  Pick<Plant, "advice" | "myAdvice">
>(({ down }, state) => {
  state.advice = down ? state.myAdvice.trim().slice(0, 120) : "";
});

export const bloom = handler<
  RequiresOwner<{ blooms: boolean }>,
  Pick<Plant, "blooms" | "level">
>(({ blooms }, state) => {
  if (state.level < 2) throw new Error("Your relatives do not see the plant.");
  state.blooms = blooms;
});

export const offer = handler<
  RequiresOwner<{ gives: boolean }>,
  Pick<Plant, "gives">
>(({ gives }, state) => {
  state.gives = gives;
});

export const suspect = handler<{ pest: string }, Pick<Plant, "pestDraft">>(
  ({ pest }, state) => {
    state.pestDraft = pest;
  },
);

/** Warns everybody who has a cutting that was taken since that month. */
export const warn = handler<
  RequiresOwner<{ pest: string; months: number }>,
  Pick<Plant, "pest" | "since" | "pestDraft">
>(({ pest, months }, state, { utcDay }) => {
  if (pest === "") throw new Error("Which insects?");
  state.pest = pest.slice(0, 15);
  state.since = earlier(monthOf(utcDay), months);
  state.pestDraft = "";
});

export const recover = handler<
  RequiresOwner<{ gone: boolean }>,
  Pick<Plant, "pest" | "since">
>(({ gone }, state) => {
  if (!gone) return;
  state.pest = "";
  state.since = "";
});

export const mourn = handler<
  RequiresOwner<{ dead: boolean }>,
  Pick<Plant, "ended" | "gives" | "blooms">
>(({ dead }, state, { utcDay }) => {
  state.ended = dead ? monthOf(utcDay) : "";
  if (dead) {
    state.gives = false;
    state.blooms = false;
  }
});

/** Refuses a cutting whose path would not fit into a record. */
function checkDepth(path: string): void {
  if (path.length >= DEPTH) {
    throw new Error("A line has room for twelve cuttings.");
  }
}

/** The next place, so that later cuttings always have higher numbers. */
function nextPlace(cuts: readonly Cut[]): number {
  let last = 0;
  for (const cut of cuts) if (cut.place > last) last = cut.place;
  if (last >= PLACES) {
    throw new Error("A page has room for eight cuttings.");
  }
  return last + 1;
}

/** Takes a cutting. Only the owner's own notes say for whom. */
export const cut = handler<
  RequiresOwner<{ message: string }>,
  Pick<Plant, "path" | "cuts" | "notes" | "ended">
>(({ message }, state, { utcDay }) => {
  if (state.ended !== "") throw new Error("This plant is dead.");
  checkDepth(state.path);
  const place = nextPlace(state.cuts);
  state.cuts.push({ place, on: monthOf(utcDay) });
  const taken = state.cuts.at(-1);
  if (taken === undefined) return;
  state.notes.push({ cut: taken, to: message.trim().slice(0, 40) });
});

/** Takes a cutting for somebody who asked on this page. */
export const cutFor = handler<
  RequiresOwner<{ letter: Letter }>,
  Pick<Plant, "path" | "asks" | "cuts" | "notes" | "ended">
>(({ letter }, state, { utcDay }) => {
  if (state.ended !== "") throw new Error("This plant is dead.");
  checkDepth(state.path);
  if (letter.answered) throw new Error("You have answered already.");
  const place = nextPlace(state.cuts);
  state.cuts.push({ place, on: monthOf(utcDay) });
  const taken = state.cuts.at(-1);
  if (taken === undefined) return;
  state.notes.push({ cut: taken, to: letter.name, from: letter.from });
  letter.answered = true;
  const asked = state.asks.find((a) => a.by === letter.from && !a.answered);
  if (asked !== undefined) asked.answered = true;
});

/**
 * Removes a cutting that did not root. Whoever asked for it can then ask for
 * another one.
 */
export const uncut = handler<
  RequiresOwner<{ cut: Cut }>,
  Pick<Plant, "asks" | "cuts" | "notes" | "claims">
>(({ cut }, state) => {
  if (cut.page !== undefined || state.claims.some((c) => c.cut === cut)) {
    throw new Error("Somebody has made a page for it.");
  }
  const note = state.notes.find((n) => n.cut === cut);
  if (note !== undefined) {
    const asked = state.asks.find((a) => a.by === note.from && a.answered);
    if (asked !== undefined) state.asks.remove(asked);
    state.notes.remove(note);
  }
  state.cuts.remove(cut);
});

/**
 * A visitor asks for a cutting. `person` is the name in the visitor's profile.
 * Without one, the name is what they wrote.
 */
export const ask = handler<
  { person: string },
  Pick<Plant, "asks" | "letters" | "gives" | "words" | "myName">
>(({ person }, state, { issuer }) => {
  if (!state.gives) throw new Error("The owner gives no cuttings now.");
  if (state.asks.some((a) => a.by === issuer && !a.answered)) {
    throw new Error("You have asked already.");
  }
  const name = (person === "" ? state.myName : person).trim().slice(0, 40);
  if (name === "") throw new Error("Write your name.");
  if (state.asks.filter((a) => !a.answered).length >= 30) {
    throw new Error("Too many people are waiting for an answer.");
  }
  state.asks.push({ by: issuer, answered: false });
  state.letters.push({
    from: issuer,
    name,
    words: state.words.trim().slice(0, 200),
    answered: false,
  });
  state.words = "";
});

/**
 * Arrives when somebody has made a page for a cutting of this plant. The page
 * says itself which cutting it is. It joins the family when the owner of this
 * plant recognizes it. Its maker can then ask for another cutting.
 */
export const rooted = handler<
  {
    root: string;
    subjects: { role: string; subject: string }[];
    target?: InstanceRef<Daughter>;
  },
  Pick<Plant, "path" | "asks" | "cuts" | "claims" | "cutting">
>(({ target }, state, { issuer }) => {
  if (target === undefined) throw new Error("No page arrived.");
  const cutting = state.cuts.find((c) =>
    target.path === `${state.path}${c.place}`
  );
  if (cutting === undefined || cutting.page !== undefined) {
    throw new Error("There is no such cutting.");
  }
  state.cutting = 0;
  if (
    state.claims.some((c) => c.by === issuer && c.cut === cutting)
  ) throw new Error("You have said so already.");
  state.claims.push({ cut: cutting, by: issuer, page: target, known: false });
  const asked = state.asks.find((a) => a.by === issuer && a.answered);
  if (asked !== undefined) state.asks.remove(asked);
});

export const recognize = handler<
  RequiresOwner<{ claim: Claim }>,
  Pick<Plant, "cuts" | "claims">
>(({ claim }) => {
  if (claim.cut.page !== undefined) {
    throw new Error("This cutting has a page already.");
  }
  claim.cut.page = claim.page;
  claim.known = true;
});

export const disown = handler<
  RequiresOwner<{ claim: Claim }>,
  Pick<Plant, "claims">
>(({ claim }, state) => {
  state.claims.remove(claim);
});

/** Links this page to the page of the plant it was cut from. */
export const adopt = handler<
  RequiresOwner<{ target: InstanceRef<Mother> }>,
  Pick<Plant, "mother" | "path">
>(({ target }, state) => {
  if (state.path === "" || `${target.path}` !== state.path.slice(0, -1)) {
    throw new Error("This plant was not cut from that one.");
  }
  state.mother = target;
});

/** Takes in a page without a claim, for example one that is older. */
export const link = handler<
  RequiresOwner<{ place: number; on: string; target?: InstanceRef<Daughter> }>,
  Pick<Plant, "path" | "cuts">
>(({ place, on, target }, state) => {
  if (!within(place - 1, PLACES)) {
    throw new Error("The number of a cutting is from 1 to 8.");
  }
  checkDepth(state.path);
  if (target !== undefined && target.path !== `${state.path}${place}`) {
    throw new Error("This page is not that cutting.");
  }
  if (!state.cuts.some((c) => c.place === place)) {
    state.cuts.push({ place, on });
  }
  const known = state.cuts.find((c) => c.place === place);
  if (known !== undefined && target !== undefined) known.page = target;
});

/** Lets the owner's visitors make pages with this program. */
export const prepare = handler<
  RequiresOwner<{ seed: string; ids: string }>,
  Pick<Plant, "seed" | "ids">
>(({ seed, ids }, state) => {
  state.seed = seed;
  state.ids = ids;
});
