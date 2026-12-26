import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Court from "./main.tsx";

/**
 * The lots depend on the seed of the run. With exactly three people besides
 * the keeper, the accuser and the accused, all three of them are drawn.
 */
export const tries = test("a case from the accusation to the stake", (t) => {
  const priya = t.owner("Priya");
  const marek = t.writer("Marek");
  const tobias = t.writer("Tobias");
  const hanneke = t.writer("Hanneke");
  const joan = t.writer("Joan");
  const samir = t.writer("Samir");
  const court = Court({});
  return [
    marek.sends(court.swearIn, { message: "Marek" }).refused("handler"),
    marek.sends(court.keepCourt, { message: "Marek" }).refused("role"),
    priya.sends(court.keepCourt, { message: "Priya" }),
    marek.sends(court.swearIn, { message: " Marek " }),
    marek.sends(court.swearIn, { message: "Marek again" }).refused("handler"),
    tobias.sends(court.swearIn, { message: "Tobias" }),
    hanneke.sends(court.swearIn, { message: "Hanneke" }),
    joan.sends(court.swearIn, { message: "Joan" }),
    marek.presses(button("Accuse somebody")),
    marek.fills(field("What happened"), "Took a call in the quiet room."),
    marek.fills(field("What the loser does"), "Brings cake."),
    marek.sends(
      court.suspectOne,
      ({ read }) => ({ person: read(court.people)[2] }),
    ),
    // Only Hanneke and Joan could judge.
    marek.sends(court.file, undefined).refused("handler"),
    samir.sends(court.swearIn, { message: "Samir" }),
    marek.sends(court.cite, ({ read }) => ({ rule: read(court.book)[1] })),
    marek.sends(court.cite, ({ read }) => ({ rule: read(court.book)[5] })),
    marek.sends(court.file, undefined),
    priya.sees(
      court.cases,
      (rows) =>
        rows.length === 1 && rows[0].title === "Marek v. Tobias" &&
        rows[0].pool === 3 && rows[0].stage === 1,
    ),
    // The lots are drawn, and nobody can see them.
    marek.sees(court.seats, []),
    priya.sees(court.seats, []),
    marek.lacks(button("Break the seal")),
    marek.sends(
      court.breakSeal,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ).refused("handler"),
    tobias.sends(
      court.breakSeal,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    tobias.sends(
      court.breakSeal,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ).refused("handler"),
    marek.sees(
      court.seats,
      (rows) =>
        rows.length === 3 &&
        rows.some((row) => row.juror === "Hanneke") &&
        rows.some((row) => row.juror === "Joan") &&
        rows.some((row) => row.juror === "Samir"),
    ),
    tobias.fills(field("What you say about it"), "It was a quiet call."),
    tobias.sends(
      court.plead,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    // Neither side votes, and a vote needs a reason.
    marek.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: true }),
    ).refused("handler"),
    joan.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: true }),
    ).refused("handler"),
    joan.fills(field("Why"), "I know what his dentist charges."),
    joan.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: true }),
    ),
    joan.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: false }),
    ).refused("handler"),
    hanneke.fills(field("Why"), "A quiet room needs no explanation."),
    hanneke.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: true }),
    ),
    priya.sees(court.opinions, []),
    joan.sees(court.opinions, []),
    priya.sends(
      court.openEnvelopes,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ).refused("handler"),
    // An envelope can be taken back while no one can have seen into it.
    joan.sends(
      court.takeBack,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    joan.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: true }),
    ),
    samir.fills(field("Why"), "The call was with me."),
    samir.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: false }),
    ),
    // The last envelope opens nothing, and no juror can.
    samir.sees(court.opinions, []),
    samir.lacks(button("Open the envelopes")),
    samir.sends(
      court.openEnvelopes,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ).refused("handler"),
    tobias.sends(
      court.openEnvelopes,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    samir.sees(
      court.opinions,
      (rows) =>
        rows.length === 3 &&
        rows.filter((row) => row.guilty).length === 2 &&
        rows.some((row) =>
          row.name === "Samir" && !row.guilty &&
          row.because === "The call was with me."
        ),
    ),
    samir.sends(
      court.takeBack,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ).refused("handler"),
    // The first juror of the majority wrote the rule.
    marek.sees(
      court.cases,
      (rows) =>
        rows[0].stage === 3 && rows[0].guilty && rows[0].tally === "2 to 1" &&
        (rows[0].by === "Joan"
          ? rows[0].holding === "I know what his dentist charges."
          : rows[0].by === "Hanneke" &&
            rows[0].holding === "A quiet room needs no explanation."),
    ),
    marek.sees(
      court.book,
      (rows) =>
        rows.length === 11 && rows[10].title === "Marek v. Tobias" &&
        rows[10].cites === "Halloran v. Pruitt; Lindqvist v. Abara" &&
        rows[1].followed === 5 && rows[1].doubted === 0 &&
        rows[5].followed === 1 && rows[5].doubted === 1,
    ),
    // Tobias lost. He says when it is done, and somebody else saw it.
    marek.sends(
      court.settle,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ).refused("handler"),
    tobias.sends(
      court.settle,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    tobias.sends(
      court.settle,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ).refused("handler"),
    marek.sends(
      court.settle,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    marek.sees(court.cases, (rows) => rows[0].settled === 2),
  ];
});

export const unknown = test("two people settle a case without accused", (t) => {
  const priya = t.owner("Priya");
  const marek = t.writer("Marek");
  const tobias = t.writer("Tobias");
  const hanneke = t.writer("Hanneke");
  const joan = t.writer("Joan");
  const court = Court({});
  return [
    priya.sends(court.keepCourt, { message: "Priya" }),
    marek.sends(court.swearIn, { message: "Marek" }),
    tobias.sends(court.swearIn, { message: "Tobias" }),
    hanneke.sends(court.swearIn, { message: "Hanneke" }),
    joan.sends(court.swearIn, { message: "Joan" }),
    marek.sends(court.describe, { charge: "Left an empty carton." }),
    marek.sends(court.askFor, { stake: "Buys the next one." }),
    marek.sends(court.file, undefined),
    priya.sends(
      court.breakSeal,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    tobias.sends(court.explain, { because: "It was empty." }),
    tobias.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: true }),
    ),
    hanneke.sends(court.explain, { because: "It was light." }),
    hanneke.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: true }),
    ),
    joan.sends(court.explain, { because: "I wanted tea." }),
    joan.sends(
      court.vote,
      ({ read }) => ({ trial: read(court.cases)[0], guilty: true }),
    ),
    priya.sends(
      court.openEnvelopes,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    // Nobody was accused, so anybody can say that the stake is done.
    joan.fills(control("button", "It is done"), ""),
    tobias.sends(
      court.settle,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    tobias.lacks(button("I have seen it")),
    tobias.sends(
      court.settle,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ).refused("handler"),
    joan.fills(control("button", "I have seen it"), ""),
    joan.sends(
      court.settle,
      ({ read }) => ({ trial: read(court.cases)[0] }),
    ),
    priya.sees(court.cases, (rows) => rows[0].settled === 2),
  ];
});

export const cites = test("a later case cites this court", (t) => {
  const priya = t.owner("Priya");
  const marek = t.writer("Marek");
  const court = Court({});
  return [
    priya.sends(court.keepCourt, { message: "Priya" }),
    marek.sends(court.swearIn, { message: "Marek" }),
    marek.sends(court.cite, ({ read }) => ({ rule: read(court.book)[0] })),
    marek.sends(court.cite, ({ read }) => ({ rule: read(court.book)[1] })),
    marek.sends(court.cite, ({ read }) => ({ rule: read(court.book)[2] })),
    marek.sends(court.cite, ({ read }) => ({ rule: read(court.book)[3] }))
      .refused("handler"),
    marek.sends(court.cite, ({ read }) => ({ rule: read(court.book)[0] })),
    marek.sends(court.cite, ({ read }) => ({ rule: read(court.book)[3] })),
    priya.sees(court.book, (rows) => rows.length === 10),
  ];
});

export const names = test("a second person of one name gets a number", (t) => {
  const priya = t.owner("Priya");
  const joan = t.writer("Joan");
  const other = t.writer("Other");
  const last = t.writer("Last");
  const court = Court({});
  return [
    priya.sends(court.keepCourt, { message: "Priya" }),
    joan.sends(court.swearIn, { message: "Joan" }),
    other.sends(court.swearIn, { message: "joan" }),
    last.sends(court.swearIn, { message: "Joan" }),
    priya.sees(
      court.people,
      (rows) =>
        rows[1].name === "Joan" && rows[2].name === "joan the Second" &&
        rows[3].name === "Joan the Third",
    ),
  ];
});
