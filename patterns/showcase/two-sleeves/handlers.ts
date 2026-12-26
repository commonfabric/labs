/** Everything a knitter or a visitor can do. */

import {
  type AdmitsSender,
  handler,
  type PatternState,
  type Principal,
  principalOf,
} from "@commonfabric/pattern-language";

import { ROUNDS } from "./chart.ts";
import { charted, offsetOf, period, stitchesIn, swapped } from "./knitting.ts";
import type { Note, Side, Slip } from "./schemas.ts";
import type { State } from "./state.ts";
import { NO_NAME } from "./wording.ts";

/** Stitches one mark can cover. */
const LONGEST_SLIP = 6;

type Knitting = Pick<State, "sleeves" | "seats" | "slips">;

/** The sleeve that this person knits. */
function ownSide(
  state: PatternState<Pick<State, "seats">>,
  issuer: Principal,
): Side {
  const seat = state.seats.find((row) => row.principal === issuer);
  if (seat === undefined) throw new Error("Choose your sleeve first.");
  return seat.side;
}

/** The name under which this person's sleeve appears. */
function ownName(
  state: PatternState<Pick<State, "sleeves">>,
  side: Side,
): string {
  return state.sleeves.find((row) => row.side === side)?.knitter ?? "";
}

/** Rounds finished on the given sleeve. */
function finished(state: PatternState<Pick<State, "sleeves">>, side: Side) {
  return state.sleeves.find((row) => row.side === side)?.done ?? 0;
}

/** The round in the viewer's close-up. */
function inView(
  state: PatternState<Pick<State, "sleeves" | "looking">>,
  side: Side,
): number {
  return state.looking ?? Math.min(finished(state, side) + 1, ROUNDS);
}

/** The other sleeve. */
function across(side: Side): Side {
  return side === "left" ? "right" : "left";
}

// ---------------------------------------------------------------------------
// Knitting
// ---------------------------------------------------------------------------

/**
 * Takes a free sleeve. A person knits one of the two. The name comes from the
 * person's own profile, and nobody types one. Taking the same sleeve again
 * brings a new name from the profile.
 */
export const sit = handler<
  { side: Side },
  Pick<State, "sleeves" | "seats" | "profile">
>(
  ({ side }, state, { issuer }) => {
    const sleeve = state.sleeves.find((row) => row.side === side);
    if (sleeve === undefined) return;
    const seat = state.seats.find((row) => row.principal === issuer);
    if (seat === undefined) {
      if (state.seats.some((row) => row.side === side)) {
        throw new Error("Someone knits this sleeve.");
      }
      state.seats.push({ side, principal: issuer });
    } else if (seat.side !== side) {
      throw new Error("You already knit the other sleeve.");
    }
    const record = state.profile?.profile;
    const name = record !== undefined &&
        principalOf(record.principal, "represents-principal") === issuer
      ? record.displayName.trim()
      : "";
    sleeve.knitter = name === "" ? NO_NAME : name;
  },
);

/** Gives up the viewer's sleeve so that someone else can continue it. */
export const leave = handler<{ side: Side }, Pick<State, "sleeves" | "seats">>(
  ({ side }, state, { issuer }) => {
    const seat = state.seats.find((row) => row.side === side);
    const sleeve = state.sleeves.find((row) => row.side === side);
    if (seat === undefined || sleeve === undefined) return;
    if (seat.principal !== issuer) throw new Error("This is not your sleeve.");
    sleeve.knitter = "";
    state.seats.remove(seat);
  },
);

/**
 * Reports a finished round. The event names the round the knitter saw, so a
 * second tap on the same button changes nothing. A knitter who finishes a round
 * without deciding about the other one's mistake has followed the chart.
 */
export const finishRound = handler<{ round: number }, Knitting>(
  ({ round }, state, { issuer }) => {
    const side = ownSide(state, issuer);
    const sleeve = state.sleeves.find((row) => row.side === side);
    if (sleeve === undefined || round !== sleeve.done + 1 || round > ROUNDS) {
      return;
    }
    sleeve.done = round;
    for (
      const slip of state.slips.filter((row) =>
        row.round === round && row.side !== side && row.answer === "open"
      )
    ) slip.answer = "chart";
  },
);

/** Takes back the last finished round after ripping it out. */
export const takeBack = handler<{ round: number }, Knitting>(
  ({ round }, state, { issuer }) => {
    const side = ownSide(state, issuer);
    const sleeve = state.sleeves.find((row) => row.side === side);
    if (sleeve === undefined || round !== sleeve.done || round < 1) return;
    sleeve.done = round - 1;
  },
);

// ---------------------------------------------------------------------------
// Mistakes
// ---------------------------------------------------------------------------

/** Marks stitches on the viewer's own sleeve that took the wrong yarn. */
export const markSlip = handler<
  { round: number; first: number; last: number; story: string },
  & Knitting
  & Pick<State, "rounds" | "pickedFirst" | "pickedLast">
>(({ round, first, last, story }, state, { issuer }) => {
  const side = ownSide(state, issuer);
  const sleeve = state.sleeves.find((row) => row.side === side);
  const repeat = state.rounds.find((row) => row.number === round)?.repeat;
  if (sleeve === undefined || repeat === undefined) {
    throw new Error("This chart has no such round.");
  }
  if (round > sleeve.done + 1) {
    throw new Error("You have not reached this round.");
  }
  const size = stitchesIn(sleeve.gauge, round);
  if (
    first < 1 || last < first || last > size || last - first >= LONGEST_SLIP ||
    first !== Math.floor(first) || last !== Math.floor(last)
  ) throw new Error("Choose one to six stitches side by side.");
  const from = offsetOf(size, first);
  const to = offsetOf(size, last);
  if (period(repeat) === 1) throw new Error("This round has only one color.");
  if (state.slips.some((row) => row.round === round && row.side === side)) {
    throw new Error("This round already has a mark on your sleeve.");
  }
  state.slips.push({
    round,
    side,
    by: ownName(state, side),
    from,
    to,
    yarns: swapped(repeat, from, to),
    charted: charted(repeat, from, to),
    answer: finished(state, across(side)) >= round ? "passed" : "open",
    story: story.trim().slice(0, 200),
    since: "",
  });
  state.pickedFirst = 0;
  state.pickedLast = 0;
});

/** Tells what happened at the viewer's own mark in the round in view. */
export const tellSlip = handler<
  { message: string },
  Knitting & Pick<State, "looking">
>(({ message }, state, { issuer }) => {
  const side = ownSide(state, issuer);
  const round = inView(state, side);
  const slip = state.slips.find((row) =>
    row.round === round && row.side === side && row.answer !== "family"
  );
  if (slip === undefined) throw new Error("Mark the stitches first.");
  slip.story = message.trim().slice(0, 200);
});

/**
 * Removes a mark made by mistake, unless the other knitter has already knit the
 * change. The record then has to keep it.
 */
export const removeSlip = handler<{ slip: Slip }, Knitting>(
  ({ slip }, state, { issuer }) => {
    const side = ownSide(state, issuer);
    if (!state.slips.includes(slip)) return;
    if (slip.side !== side || slip.answer === "family") {
      throw new Error("This is not your mark.");
    }
    if (
      slip.answer === "same" && finished(state, across(side)) >= slip.round
    ) throw new Error("Both sleeves have this change now.");
    state.slips.remove(slip);
  },
);

/** Decides about the other knitter's mistake until the round is finished. */
export const answerSlip = handler<
  { slip: Slip; answer: "same" | "chart" },
  Knitting
>(({ slip, answer }, state, { issuer }) => {
  const side = ownSide(state, issuer);
  if (!state.slips.includes(slip)) return;
  if (slip.side === side || slip.answer === "family") {
    throw new Error("The other knitter decides about this one.");
  }
  if (finished(state, side) >= slip.round) {
    throw new Error("You have already finished this round.");
  }
  slip.answer = answer;
});

// ---------------------------------------------------------------------------
// Notes
// ---------------------------------------------------------------------------

/** The words of a note, without the spaces around them. */
function noteText(text: string): string {
  const said = text.trim().slice(0, 400);
  if (said === "") throw new Error("Write the note first.");
  return said;
}

/** Pins advice to a round for both knitters. */
export const addNote = handler<
  { round: number; text: string },
  Pick<State, "sleeves" | "seats" | "notes">
>(({ round, text }, state, { issuer }) => {
  const side = ownSide(state, issuer);
  if (round < 1 || round > ROUNDS || round !== Math.floor(round)) {
    throw new Error("This chart has no such round.");
  }
  state.notes.push({
    round,
    side,
    by: ownName(state, side),
    text: noteText(text),
  });
});

/** Pins advice to the round in view, as the field on the page sends it. */
export const noteHere = handler<
  { message: string },
  Pick<State, "sleeves" | "seats" | "notes" | "looking">
>(({ message }, state, { issuer }) => {
  const side = ownSide(state, issuer);
  const round = inView(state, side);
  state.notes.push({
    round,
    side,
    by: ownName(state, side),
    text: noteText(message),
  });
});

/** Removes a note. Either knitter may tidy up. */
export const removeNote = handler<
  { note: Note },
  Pick<State, "seats" | "notes">
>(
  ({ note }, state, { issuer }) => {
    ownSide(state, issuer);
    if (state.notes.includes(note)) state.notes.remove(note);
  },
);

// ---------------------------------------------------------------------------
// The next sweater
// ---------------------------------------------------------------------------

/** The calendar year of a day counted from the start of 1970. */
function yearOf(utcDay: number): number {
  return 1970 + Math.floor((utcDay + 0.5) / 365.2425);
}

/** The changes in a finished sweater, in words. */
function record(state: PatternState<Pick<State, "slips">>): string {
  const both = state.slips.filter((row) =>
    row.answer === "same" || row.answer === "family"
  ).toSorted((a, b) => a.round - b.round).map((row) => `${row.round}`);
  const one = state.slips.filter((row) =>
    row.answer === "chart" || row.answer === "passed" || row.answer === "open"
  ).toSorted((a, b) => a.round - b.round).map((row) => `${row.round}`);
  if (both.length + one.length === 0) return "No changes.";
  return [
    both.length === 0 ? "" : `On both sleeves: round ${both.join(", ")}.`,
    one.length === 0 ? "" : `On one sleeve only: round ${one.join(", ")}.`,
  ].filter((part) => part !== "").join(" ");
}

/**
 * Files the finished sweater and casts on the next one for the person that the
 * message names. Changes that both sleeves have stay in the chart. Changes on
 * one sleeve leave with that sweater.
 */
export const startAnother = handler<
  { message: string },
  Knitting & Pick<State, "wearer" | "sweaters" | "looking">
>(
  ({ message }, state, { issuer, utcDay }) => {
    ownSide(state, issuer);
    const name = message.trim().slice(0, 40);
    if (name === "") throw new Error("Say who the next sweater is for.");
    if (state.sleeves.some((row) => row.done < ROUNDS)) {
      throw new Error("Finish both sleeves first.");
    }
    const worn = state.wearer;
    // At least the person who asks has a sleeve and a name on it.
    const left = ownName(state, "left");
    const right = ownName(state, "right");
    state.sweaters.push({
      wearer: worn,
      year: yearOf(utcDay),
      story: `Knit by ${left}${
        left === "" || right === "" ? "" : " and "
      }${right}. ${record(state)}`,
    });
    for (const slip of state.slips.slice()) {
      if (slip.answer === "same") {
        slip.answer = "family";
        slip.since = worn;
      } else if (slip.answer !== "family") state.slips.remove(slip);
    }
    for (const sleeve of state.sleeves.slice()) {
      sleeve.done = 0;
      sleeve.example = "";
    }
    state.wearer = name;
    state.looking = undefined;
  },
);

/** Sets the viewer's gauge while the sleeve is still only a cuff. */
export const setGauge = handler<
  { gauge: number },
  Pick<State, "sleeves" | "seats">
>(({ gauge }, state, { issuer }) => {
  const side = ownSide(state, issuer);
  const sleeve = state.sleeves.find((row) => row.side === side);
  if (sleeve === undefined || sleeve.done > 0) {
    throw new Error("The stitches are already on the needle.");
  }
  if (gauge < 21 || gauge > 26 || gauge !== Math.floor(gauge)) {
    throw new Error("This chart fits 21 to 26 stitches in 10 cm.");
  }
  sleeve.gauge = gauge;
});

// ---------------------------------------------------------------------------
// Looking around, which stays in this tab
// ---------------------------------------------------------------------------

/** Opens a round in the close-up. Round zero follows the viewer's sleeve. */
export const look = handler<
  AdmitsSender<{ round: number }>,
  Pick<State, "looking" | "pickedFirst" | "pickedLast">
>(({ round }, state) => {
  state.looking = round < 1 ? undefined : Math.min(round, ROUNDS);
  state.pickedFirst = 0;
  state.pickedLast = 0;
});

/** Moves the close-up around the sleeve by whole repeats. */
export const turn = handler<
  AdmitsSender<{ aside: number }>,
  Pick<State, "aside" | "pickedFirst" | "pickedLast">
>(({ aside }, state) => {
  state.aside = Math.max(-3, Math.min(3, Math.round(aside)));
  state.pickedFirst = 0;
  state.pickedLast = 0;
});

/**
 * Picks stitches in the close-up. A first tap picks one stitch, a tap on a
 * stitch nearby picks everything between, and a tap on a single picked stitch
 * lets it go. Stitch zero lets all of them go.
 */
export const pick = handler<
  { stitch: number },
  Pick<State, "pickedFirst" | "pickedLast">
>(({ stitch }, state) => {
  const first = state.pickedFirst;
  const last = state.pickedLast;
  if (stitch < 1 || first === stitch && last === stitch) {
    state.pickedFirst = 0;
    state.pickedLast = 0;
  } else if (
    first > 0 && first === last && Math.abs(first - stitch) < LONGEST_SLIP
  ) {
    state.pickedFirst = Math.min(first, stitch);
    state.pickedLast = Math.max(first, stitch);
  } else {
    state.pickedFirst = stitch;
    state.pickedLast = stitch;
  }
});
