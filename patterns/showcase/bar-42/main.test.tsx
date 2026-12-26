/** Runs the score as the conductor and as singers. */

import { button, test } from "@commonfabric/pattern-language/test";

import Score from "./main.tsx";

export const opened = test("only the conductor opens the score", (t) => {
  const marek = t.owner("Marek");
  const rosa = t.writer("Rosa");
  const score = Score({});
  return [
    rosa.lacks(button("Open the score")),
    rosa.sends(score.prepare, { conductor: "Rosa" }).refused("policy"),
    marek.presses(button("Open the score")),
    marek.sends(score.prepare, { conductor: "" }).refused("handler"),
    // The invented singers have marks, and no singer reads them.
    marek.sees(score.readable, 18),
    rosa.sees(score.readable, 0),
    rosa.sends(score.dismiss, { all: true }).refused("policy"),
    marek.sends(score.dismiss, { all: true }),
    marek.sees(score.readable, 0),
  ];
});

export const marks =
  test("only the singer and the conductor read a mark", (t) => {
    const marek = t.owner("Marek");
    const rosa = t.writer("Rosa");
    const yusuf = t.writer("Yusuf");
    const score = Score({});
    return [
      marek.sends(score.prepare, { conductor: "Marek" }),
      marek.sends(score.dismiss, { all: true }),
      rosa.sends(score.mark, { at: 42, words: "Too low." }).refused("handler"),
      rosa.sends(score.sing, { voice: 3, name: "Rosa" }),
      rosa.sends(score.sing, { voice: 6, name: "Rosa" }).refused("handler"),
      rosa.sends(score.mark, { at: 42, words: " Too low. " }),
      rosa.sends(score.mark, { at: 57, words: "Too low." }).refused("handler"),
      rosa.sends(score.mark, { at: 43, words: "  " }).refused("handler"),
      // A second mark at the same bar takes the place of the first.
      rosa.sends(score.mark, { at: 42, words: "Where is my note?" }),
      rosa.sees(score.readable, 1),
      yusuf.sends(score.sing, { voice: 4, name: "" }),
      yusuf.sees(score.readable, 0),
      yusuf.sends(score.mark, { at: 42, words: "Too fast." }),
      yusuf.sees(score.readable, 1),
      marek.sees(score.readable, 2),
    ];
  });

export const rehearsal = test("a tap turns every page once", (t) => {
  const marek = t.owner("Marek");
  const rosa = t.writer("Rosa");
  const score = Score({});
  return [
    marek.sends(score.prepare, { conductor: "Marek" }),
    rosa.sees(score.from, 1),
    rosa.sends(score.tap, { bar: 3 }).refused("policy"),
    marek.sends(score.tap, { bar: 47 }),
    rosa.sees(score.now, 47),
    rosa.sees(score.from, 45),
    // Rosa leafs, and stays there until the next tap.
    rosa.sends(score.turn, { from: 9 }),
    rosa.sees(score.from, 9),
    marek.sees(score.from, 45),
    marek.sends(score.tap, { bar: 6 }),
    rosa.sees(score.from, 5),
    rosa.sends(score.rest, { over: true }).refused("policy"),
    marek.sends(score.rest, { over: true }),
    rosa.sees(score.now, 0),
  ];
});

export const plan = test("the conductor plans the next rehearsal", (t) => {
  const marek = t.owner("Marek");
  const rosa = t.writer("Rosa");
  const score = Score({});
  return [
    marek.sends(score.prepare, { conductor: "Marek" }),
    rosa.sees(score.plan, "The next rehearsal has no plan yet."),
    rosa.sends(score.pick, { bar: 3, first: 0 }).refused("policy"),
    marek.sends(score.pick, { bar: 51, first: 0 }),
    marek.sends(score.pick, { bar: 38, first: 51 }),
    rosa.sees(score.plan, "Tomorrow: bars 38 to 51."),
    marek.sends(score.pick, { bar: 5, first: 5 }),
    rosa.sees(score.plan, "Tomorrow: bars 38 to 51, then 5."),
    marek.sends(score.meet, { days: 0 }),
    rosa.sees(score.plan, "Today: bars 38 to 51, then 5."),
  ];
});
