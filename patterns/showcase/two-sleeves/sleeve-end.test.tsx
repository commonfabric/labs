/** The last round, and what the chart keeps for the next sweater. */

import { test } from "@commonfabric/pattern-language/test";

import TwoSleeves from "./main.tsx";

/** A short way to a sweater with one round left on each sleeve. */
export const another = test("a finished sweater leaves its changes", (t) => {
  const solveig = t.owner("Solveig");
  const callum = t.writer("Callum");
  const sweater = TwoSleeves({
    wearer: "Eirik",
    sleeves: [
      { side: "left", knitter: "", example: "", gauge: 26, done: 107 },
      { side: "right", knitter: "", example: "", gauge: 22, done: 107 },
    ],
    slips: [
      {
        round: 20,
        side: "left",
        by: "Someone",
        from: 4,
        to: 3,
        yarns: "bw",
        charted: "wb",
        answer: "same",
        story: "",
        since: "",
      },
      {
        round: 35,
        side: "right",
        by: "Someone",
        from: 3,
        to: 2,
        yarns: "wb",
        charted: "bw",
        answer: "chart",
        story: "",
        since: "",
      },
      {
        round: 108,
        side: "right",
        by: "Someone",
        from: 3,
        to: 2,
        yarns: "ww",
        charted: "bb",
        answer: "open",
        story: "",
        since: "",
      },
    ],
    sweaters: [],
  });
  return [
    solveig.sends(sweater.sit, { side: "left" }),
    callum.sends(sweater.sit, { side: "right" }),
    solveig.sends(sweater.startAnother, { message: "Liv" })
      .refused("handler"),
    solveig.sends(sweater.finishRound, { round: 108 }),
    callum.sends(sweater.finishRound, { round: 108 }),
    callum.sends(sweater.finishRound, { round: 109 }),
    // Solveig knit the round without deciding, so they followed the chart.
    callum.sees(sweater.slips, [
      { round: 20, answer: "same" },
      { round: 35, answer: "chart" },
      { round: 108, answer: "chart" },
    ]),
    solveig.sees(sweater.complete, true),
    callum.sends(sweater.startAnother, { message: "Liv" }),
    solveig.sees(sweater.wearer, "Liv"),
    solveig.sees(sweater.sleeves, [{ done: 0 }, { done: 0 }]),
    solveig.sees(sweater.slips, [
      { round: 20, answer: "family", since: "Eirik" },
    ]),
    solveig.sees(sweater.sweaters, [{
      wearer: "Eirik",
      story:
        "Knit by Someone without a profile and Someone without a profile. On both sleeves: round 20. On one sleeve only: round 35, 108.",
    }]),
    // The gauge can change while there is only a cuff.
    solveig.sends(sweater.setGauge, { gauge: 24 }),
    solveig.sends(sweater.setGauge, { gauge: 30 }).refused("handler"),
    solveig.sends(sweater.finishRound, { round: 1 }),
    solveig.sends(sweater.setGauge, { gauge: 25 }).refused("handler"),
  ];
});
