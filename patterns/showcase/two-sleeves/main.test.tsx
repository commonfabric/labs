/** Two knitters share a chart, keep their own rounds and settle a mistake. */

import { field, including, test } from "@commonfabric/pattern-language/test";

import TwoSleeves from "./main.tsx";

/** The first visit already shows a sweater in progress. */
export const opens = test("opens on a sweater in progress", (t) => {
  const solveig = t.owner("Solveig");
  const sweater = TwoSleeves({});
  return [
    solveig.sees(sweater.wearer, "Eirik"),
    solveig.sees(sweater.sleeves, [
      { side: "left", knitter: "", example: "Tiril", done: 46 },
      { side: "right", knitter: "", example: "Ingunn", done: 62 },
    ]),
    solveig.sees(sweater.complete, false),
    solveig.sees(sweater.mine, undefined),
  ];
});

/** Each person takes one sleeve, and nobody else can report its rounds. */
export const seats = test("each knitter reports only their own sleeve", (t) => {
  const solveig = t.owner("Solveig");
  const callum = t.writer("Callum");
  const mari = t.reader("Mari");
  const sweater = TwoSleeves({});
  return [
    solveig.sends(sweater.finishRound, { round: 47 }).refused("handler"),
    solveig.sends(sweater.sit, { side: "left" }),
    callum.sends(sweater.sit, { side: "left" }).refused("handler"),
    callum.sends(sweater.sit, { side: "right" }),
    solveig.sees(sweater.mine, "left"),
    callum.sees(sweater.mine, "right"),
    solveig.sends(sweater.sit, { side: "right" }).refused("handler"),
    mari.sends(sweater.sit, { side: "left" }).refused("handler"),

    solveig.sends(sweater.finishRound, { round: 47 }),
    callum.sees(sweater.sleeves, [
      { side: "left", done: 47 },
      { side: "right", done: 62 },
    ]),
    callum.sends(sweater.finishRound, { round: 63 }),
    solveig.sees(sweater.sleeves, [{ done: 47 }, { done: 63 }]),
    mari.sees(sweater.sleeves, [{ done: 47 }, { done: 63 }]),
  ];
});

/** A second tap on the same button must not count another round. */
export const doubleTap = test("a repeated tap counts one round", (t) => {
  const solveig = t.owner("Solveig");
  const sweater = TwoSleeves({});
  return [
    solveig.sends(sweater.sit, { side: "left" }),
    solveig.sends(sweater.finishRound, { round: 47 }),
    solveig.sends(sweater.finishRound, { round: 47 }),
    solveig.sees(sweater.sleeves, [{ done: 47 }, { done: 62 }]),
    solveig.sends(sweater.takeBack, { round: 47 }),
    solveig.sends(sweater.takeBack, { round: 47 }),
    solveig.sees(sweater.sleeves, [{ done: 46 }, { done: 62 }]),
  ];
});

/** The other knitter decides about a mistake until they knit that round. */
export const decide = test("the other knitter decides about a mistake", (t) => {
  const solveig = t.owner("Solveig");
  const callum = t.writer("Callum");
  const sweater = TwoSleeves({});
  return [
    solveig.sends(sweater.sit, { side: "left" }),
    callum.sends(sweater.sit, { side: "right" }),
    solveig.sees(sweater.ahead, [{ round: 59, yarns: "bb", answer: "open" }]),
    callum.sends(sweater.answerSlip, ({ read }) => ({
      slip: read(sweater.slips)[3],
      answer: "same",
    })).refused("handler"),
    solveig.sends(sweater.answerSlip, ({ read }) => ({
      slip: read(sweater.slips)[3],
      answer: "same",
    })),
    callum.sees(sweater.slips, including([{ round: 59, answer: "same" }])),
    solveig.sends(sweater.answerSlip, ({ read }) => ({
      slip: read(sweater.slips)[3],
      answer: "chart",
    })),
    callum.sees(sweater.slips, including([{ round: 59, answer: "chart" }])),
    solveig.sends(sweater.answerSlip, ({ read }) => ({
      slip: read(sweater.slips)[1],
      answer: "chart",
    })).refused("handler"),
  ];
});

/** A decision to copy a mistake counts only after that round. */
export const correct = test("a mark can go until both sleeves have it", (t) => {
  const solveig = t.owner("Solveig");
  const callum = t.writer("Callum");
  const sweater = TwoSleeves({
    sleeves: [
      { side: "left", knitter: "", example: "", gauge: 26, done: 57 },
      { side: "right", knitter: "", example: "", gauge: 22, done: 62 },
    ],
  });
  return [
    solveig.sends(sweater.sit, { side: "left" }),
    callum.sends(sweater.sit, { side: "right" }),
    solveig.sends(sweater.answerSlip, ({ read }) => ({
      slip: read(sweater.slips)[3],
      answer: "same",
    })),
    solveig.sends(sweater.finishRound, { round: 58 }),
    solveig.sends(sweater.finishRound, { round: 59 }),
    callum.sends(sweater.removeSlip, ({ read }) => ({
      slip: read(sweater.slips)[3],
    })).refused("handler"),
    solveig.sends(sweater.takeBack, { round: 59 }),
    callum.sends(sweater.removeSlip, ({ read }) => ({
      slip: read(sweater.slips)[3],
    })),
    solveig.sees(sweater.slips, (slips) => slips.length === 3),
  ];
});

/** Marks use the knitter's own stitch count and the other yarn of the round. */
export const marks = test("a knitter marks stitches on their sleeve", (t) => {
  const solveig = t.owner("Solveig");
  const callum = t.writer("Callum");
  const sweater = TwoSleeves({});
  return [
    solveig.sends(sweater.sit, { side: "left" }),
    callum.sends(sweater.sit, { side: "right" }),
    // Round 61 has 72 stitches at Callum's gauge, so stitch 37 is the middle.
    callum.sends(sweater.markSlip, {
      round: 61,
      first: 36,
      last: 37,
      story: "  Dropped my glasses. ",
    }),
    solveig.sees(
      sweater.slips,
      including([{
        round: 61,
        side: "right",
        by: "Someone without a profile",
        from: 1,
        to: 0,
        yarns: "bb",
        answer: "open",
        story: "Dropped my glasses.",
      }]),
    ),
    callum.sends(sweater.markSlip, {
      round: 61,
      first: 30,
      last: 30,
      story: "",
    })
      .refused("handler"),
    // Callum is on round 63 and cannot have made a mistake in round 64.
    callum.sends(sweater.markSlip, {
      round: 64,
      first: 30,
      last: 30,
      story: "",
    })
      .refused("handler"),
    // Round 56 is plain white.
    callum.sends(sweater.markSlip, {
      round: 56,
      first: 30,
      last: 30,
      story: "",
    })
      .refused("handler"),
    callum.sends(sweater.markSlip, {
      round: 60,
      first: 30,
      last: 36,
      story: "",
    })
      .refused("handler"),
    // Callum is already past round 45, so they have nothing to decide.
    solveig.sends(sweater.markSlip, {
      round: 45,
      first: 40,
      last: 40,
      story: "",
    }),
    callum.sees(sweater.slips, including([{ round: 45, answer: "passed" }])),
    callum.sees(sweater.ahead, []),
    // Words about a mark can follow it, from the round in view.
    callum.sends(sweater.tellSlip, { message: "Which one?" })
      .refused("handler"),
    callum.sends(sweater.look, { round: 61 }),
    callum.sends(sweater.tellSlip, { message: " Dropped them again. " }),
    solveig.sees(
      sweater.slips,
      including([{ round: 61, story: "Dropped them again." }]),
    ),
    solveig.sends(sweater.removeSlip, ({ read }) => ({
      slip: read(sweater.slips)[4],
    })).refused("handler"),
    callum.sends(sweater.removeSlip, ({ read }) => ({
      slip: read(sweater.slips)[4],
    })),
    solveig.sees(sweater.ahead, [{ round: 59 }]),
  ];
});

/** Notes belong to a round and reach both knitters. */
export const notes = test("a note is pinned to the round in view", (t) => {
  const solveig = t.owner("Solveig");
  const callum = t.writer("Callum");
  const mari = t.reader("Mari");
  const sweater = TwoSleeves({});
  return [
    solveig.sends(sweater.addNote, { round: 47, text: "Hello" })
      .refused("handler"),
    callum.sends(sweater.sit, { side: "right" }),
    callum.fills(field("New note"), "Third heart is the tricky one."),
    callum.presses(field("New note")),
    mari.sees(
      sweater.notes,
      including([{ round: 63, text: "Third heart is the tricky one." }]),
    ),
    callum.sends(sweater.addNote, { round: 63, text: "   " })
      .refused("handler"),
    callum.sends(sweater.addNote, { round: 109, text: "Too far" })
      .refused("handler"),
  ];
});
