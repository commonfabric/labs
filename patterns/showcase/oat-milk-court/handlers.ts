/** Everything that anybody can do in the court. */

import {
  handler,
  type PatternState,
  type Principal,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import { drawThree } from "./lots.ts";
import type { Case, Court, Person, Rule } from "./schemas.ts";

/** How many people judge a case. */
export const JURY = 3;

/** The longest charge, plea or reason. */
const LONGEST = 240;

function personOf(
  state: PatternState<Pick<Court, "people">>,
  issuer: Principal,
): Person {
  const person = state.people.find((p) => p.principal === issuer);
  if (person === undefined) throw new Error("Swear in first.");
  return person;
}

/** Trims what somebody wrote and refuses nothing at all and far too much. */
function words(text: string): string {
  const trimmed = text.trim();
  if (trimmed === "") throw new Error("Write something first.");
  if (trimmed.length > LONGEST) throw new Error("Make it shorter.");
  return trimmed;
}

/**
 * Gives a person the name they bring. A name is only a claim, so whoever comes
 * second with the same one gets a number.
 */
function newName(
  state: PatternState<Pick<Court, "people">>,
  issuer: Principal,
  message: string,
): string {
  if (state.people.some((p) => p.principal === issuer)) {
    throw new Error("You have sworn in already.");
  }
  const name = message.trim();
  if (name === "" || name.length > 40) throw new Error("Write your name.");
  const same = name.toLowerCase();
  const before = state.people.filter((p) =>
    p.name.toLowerCase() === same ||
    p.name.toLowerCase().startsWith(`${same} the `)
  ).length;
  return before === 0
    ? name
    : before === 1
    ? `${name} the Second`
    : before === 2
    ? `${name} the Third`
    : `${name} the ${before + 1}th`;
}

export const swearIn = handler<{ message: string }, Pick<Court, "people">>(
  ({ message }, state, { issuer }) => {
    if (!state.people.some((p) => p.keeper)) {
      throw new Error("Somebody has to keep the court first.");
    }
    const name = newName(state, issuer, message);
    state.people.push({ principal: issuer, name, keeper: false });
  },
);

/**
 * Swears in an owner of the space. An owner could install another version of
 * this program and read the envelopes, and so never sits on a jury.
 */
export const keepCourt = handler<
  RequiresOwner<{ message: string }>,
  Pick<Court, "people">
>(({ message }, state, { issuer }) => {
  const name = newName(state, issuer, message);
  state.people.push({ principal: issuer, name, keeper: true });
});

export const look = handler<{ number: number }, Pick<Court, "chosen">>(
  ({ number }, state) => {
    state.chosen = number;
  },
);

/** Follows a link that ends in `#case=4`. */
export const lookUp = handler<
  { detail: { value: string } },
  Pick<Court, "chosen">
>(({ detail }, state) => {
  const number = Number(detail.value);
  state.chosen = Number.isInteger(number) && number > 0 ? number : 0;
});

export const startFiling = handler<void, Pick<Court, "filing">>((_, state) => {
  state.filing = true;
});

export const stopFiling = handler<void, Pick<Court, "filing">>((_, state) => {
  state.filing = false;
});

export const suspectOne = handler<{ person: Person }, Pick<Court, "suspect">>(
  ({ person }, state) => {
    state.suspect = person;
  },
);

export const suspectNobody = handler<void, Pick<Court, "suspect">>(
  (_, state) => {
    state.suspect = undefined;
  },
);

/** These four write the same drafts as the text fields, in one step. */
export const describe = handler<{ charge: string }, Pick<Court, "charge">>(
  ({ charge }, state) => {
    state.charge = charge;
  },
);

export const askFor = handler<{ stake: string }, Pick<Court, "stake">>(
  ({ stake }, state) => {
    state.stake = stake;
  },
);

export const explain = handler<{ because: string }, Pick<Court, "because">>(
  ({ because }, state) => {
    state.because = because;
  },
);

export const prepare = handler<{ plea: string }, Pick<Court, "plea">>(
  ({ plea }, state) => {
    state.plea = plea;
  },
);

type Typed = { detail: { value: string } };

export const writeCharge = handler<Typed, Pick<Court, "charge">>(
  ({ detail }, state) => {
    state.charge = detail.value;
  },
);

export const writeStake = handler<Typed, Pick<Court, "stake">>(
  ({ detail }, state) => {
    state.stake = detail.value;
  },
);

export const writePlea = handler<Typed, Pick<Court, "plea">>(
  ({ detail }, state) => {
    state.plea = detail.value;
  },
);

export const writeBecause = handler<Typed, Pick<Court, "because">>(
  ({ detail }, state) => {
    state.because = detail.value;
  },
);

/** Puts a rule into the accusation, or takes it out again. */
export const cite = handler<{ rule: Rule }, Pick<Court, "cited">>(
  ({ rule }, state) => {
    const present = state.cited.find((c) => c.rule === rule);
    if (present !== undefined) state.cited.remove(present);
    else if (state.cited.length >= 3) {
      throw new Error("Three earlier cases are enough.");
    } else state.cited.push({ rule });
  },
);

type Filing = Pick<
  Court,
  | "people"
  | "cases"
  | "lots"
  | "citations"
  | "filing"
  | "charge"
  | "stake"
  | "suspect"
  | "cited"
  | "chosen"
>;

/**
 * Files the accusation and draws the jury in one step. The lots stay sealed
 * until somebody else breaks the seal. By then the case has been touched by
 * another person, so the accuser can no longer take it back and draw again.
 */
export const file = handler<void, Filing>((_, state, { issuer, random }) => {
  const accuser = personOf(state, issuer);
  const accused = state.suspect;
  const charge = words(state.charge);
  const stake = words(state.stake);
  const eligible = state.people.filter((p) =>
    !p.keeper && p !== accuser && p !== accused
  );
  if (eligible.length < JURY) throw new Error("There are too few jurors.");
  const names = accused === undefined
    ? `${accuser.name} v. Persons Unknown`
    : accused === accuser
    ? `${accuser.name} v. ${accuser.name}`
    : `${accuser.name} v. ${accused.name}`;
  const earlier = state.cases.filter((c) =>
    c.accuser === accuser && c.accused === accused
  )
    .length;
  const number = state.cases.length + 1;
  state.cases.push({
    number,
    title: earlier === 0 ? names : `${names}, no. ${earlier + 1}`,
    charge,
    stake,
    accuser,
    pool: eligible.length,
    plea: "",
    stage: 1,
    guilty: false,
    tally: "",
    holding: "",
    by: "",
    settled: 0,
  });
  const trial = state.cases.at(-1);
  const drawn = drawThree(random(), random(), random(), eligible.length);
  const first = eligible.at(drawn.first);
  const second = eligible.at(drawn.second);
  const third = eligible.at(drawn.third);
  if (
    trial === undefined || first === undefined || second === undefined ||
    third === undefined
  ) throw new Error("The lots could not be drawn.");
  if (accused !== undefined) trial.accused = accused;
  state.lots.push({ trial, first, second, third });
  for (const { rule } of state.cited) state.citations.push({ trial, rule });
  for (const c of state.cited.slice()) state.cited.remove(c);
  state.charge = "";
  state.stake = "";
  state.suspect = undefined;
  state.filing = false;
  state.chosen = number;
});

/** Shows who was drawn. The accuser cannot do this. */
export const breakSeal = handler<
  { trial: Case },
  Pick<Court, "people" | "cases" | "lots" | "seats" | "chosen">
>(({ trial }, state, { issuer }) => {
  if (personOf(state, issuer) === trial.accuser) {
    throw new Error("Somebody else has to break the seal.");
  }
  const lot = state.lots.find((l) => l.trial === trial);
  if (trial.stage !== 1 || lot === undefined) {
    throw new Error("The seal is broken already.");
  }
  trial.stage = 2;
  state.chosen = trial.number;
  for (const place of [1, 2, 3]) {
    const juror = place === 1
      ? lot.first
      : place === 2
      ? lot.second
      : lot.third;
    state.seats.push({ trial, juror, place, voted: false });
  }
});

export const plead = handler<{ trial: Case }, Pick<Court, "people" | "plea">>(
  ({ trial }, state, { issuer }) => {
    if (personOf(state, issuer) !== trial.accused || trial.stage === 3) {
      throw new Error("Only the accused can answer, and not afterward.");
    }
    trial.plea = words(state.plea);
    state.plea = "";
  },
);

/** Puts a vote and its reason into an envelope. */
export const vote = handler<
  { trial: Case; guilty: boolean },
  Pick<Court, "people" | "seats" | "ballots" | "because" | "chosen">
>(({ trial, guilty }, state, { issuer }) => {
  const juror = personOf(state, issuer);
  const seat = state.seats.find((s) => s.trial === trial && s.juror === juror);
  if (seat === undefined || seat.voted || trial.stage !== 2) {
    throw new Error("You have no vote in this case.");
  }
  const because = words(state.because);
  state.ballots.push({ trial, juror, place: seat.place, guilty, because });
  seat.voted = true;
  state.because = "";
  state.chosen = trial.number;
});

/** Gives a juror the envelope back while nobody can have seen into it. */
export const takeBack = handler<
  { trial: Case },
  Pick<Court, "people" | "seats" | "ballots" | "because">
>(({ trial }, state, { issuer }) => {
  const juror = personOf(state, issuer);
  const seat = state.seats.find((s) => s.trial === trial && s.juror === juror);
  const ballot = state.ballots.find((b) =>
    b.trial === trial && b.juror === juror
  );
  if (seat === undefined || ballot === undefined || trial.stage !== 2) {
    throw new Error("It is too late for that.");
  }
  state.because = ballot.because;
  state.ballots.remove(ballot);
  seat.voted = false;
});

/**
 * Opens all envelopes in one step and writes the verdict. A juror cannot do
 * this, so nobody sees the votes while their own can still be changed. The
 * votes are copied, so a juror who withdraws one later changes nothing.
 */
export const openEnvelopes = handler<
  { trial: Case },
  Pick<
    Court,
    | "people"
    | "seats"
    | "ballots"
    | "opinions"
    | "book"
    | "citations"
    | "chosen"
  >
>(({ trial }, state, { issuer }) => {
  const opener = personOf(state, issuer);
  const ballots = state.ballots.filter((b) => b.trial === trial);
  if (trial.stage !== 2 || ballots.length !== JURY) {
    throw new Error("Not all envelopes are in.");
  }
  if (ballots.some((b) => b.juror === opener)) {
    throw new Error("A juror cannot open the envelopes.");
  }
  const against = ballots.filter((b) => b.guilty).length;
  const guilty = against > JURY - against;
  const tally = guilty
    ? `${against} to ${JURY - against}`
    : `${JURY - against} to ${against}`;
  let holding = "";
  let by = "";
  for (const place of [1, 2, 3]) {
    const ballot = ballots.find((b) => b.place === place);
    if (ballot === undefined) throw new Error("An envelope is missing.");
    state.opinions.push({
      trial,
      name: ballot.juror.name,
      place,
      guilty: ballot.guilty,
      because: ballot.because,
    });
    if (holding === "" && ballot.guilty === guilty) {
      holding = ballot.because;
      by = ballot.juror.name;
    }
  }
  let cites = "";
  for (const { rule } of state.citations.filter((c) => c.trial === trial)) {
    cites = cites === "" ? rule.title : `${cites}; ${rule.title}`;
    if (rule.guilty === guilty) rule.followed += 1;
    else rule.doubted += 1;
  }
  trial.stage = 3;
  state.chosen = trial.number;
  trial.guilty = guilty;
  trial.tally = tally;
  trial.holding = holding;
  trial.by = by;
  state.book.push({
    from: "",
    number: trial.number,
    year: "",
    title: trial.title,
    charge: trial.charge,
    guilty,
    tally,
    holding,
    by,
    outcome: trial.stake,
    cites,
    followed: 0,
    doubted: 0,
  });
});

/**
 * The loser says that the stake is paid, and somebody else confirms it. With
 * nobody accused, a guilty verdict has no loser, and anybody can say it.
 */
export const settle = handler<{ trial: Case }, Pick<Court, "people">>(
  ({ trial }, state, { issuer }) => {
    const person = personOf(state, issuer);
    const loser = trial.guilty ? trial.accused : trial.accuser;
    if (trial.stage !== 3 || trial.settled === 2) {
      throw new Error("There is nothing to settle.");
    }
    if (trial.settled === 0) {
      if (loser !== undefined && loser !== person) {
        throw new Error("The loser says when it is done.");
      }
      trial.settled = 1;
      trial.payer = person;
    } else {
      if (loser === person || trial.payer === person) {
        throw new Error("Somebody else has to have seen it.");
      }
      trial.settled = 2;
    }
  },
);
