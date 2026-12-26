/** Checks the chart, the stitch counts and the written instructions. */

import { test } from "@commonfabric/pattern-language/test";

import Swatch from "./swatch.tsx";

/** The chart itself, which is the same at every gauge. */
export const chart = test("every round of the chart can be knit", (t) => {
  const tiril = t.owner("Tiril");
  const swatch = Swatch({});
  return [
    tiril.sees(swatch.rounds, 108),
    tiril.sees(
      swatch.numbers,
      "1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99 100 101 102 103 104 105 106 107 108",
    ),
    tiril.sees(swatch.lopsided, ""),
    tiril.sees(swatch.unknittable, ""),
    tiril.sees(swatch.miscolored, ""),
  ];
});

/** Every round is checked at every gauge that a knitter can choose. */
export const gauges = test("the written rounds match the chart", (t) => {
  const tiril = t.owner("Tiril");
  const g21 = Swatch({ gauge: 21 });
  const g22 = Swatch({ gauge: 22 });
  const g23 = Swatch({ gauge: 23 });
  const g24 = Swatch({ gauge: 24 });
  const g25 = Swatch({ gauge: 25 });
  const g26 = Swatch({ gauge: 26 });
  return [
    tiril.sees(g21.fits, true),
    tiril.sees(g21.miscounted, ""),
    tiril.sees(g21.miswrittenLow, ""),
    tiril.sees(g21.miswrittenMiddle, ""),
    tiril.sees(g21.miswrittenHigh, ""),
    tiril.sees(g22.fits, true),
    tiril.sees(g22.miscounted, ""),
    tiril.sees(g22.miswrittenLow, ""),
    tiril.sees(g22.miswrittenMiddle, ""),
    tiril.sees(g22.miswrittenHigh, ""),
    tiril.sees(g23.fits, true),
    tiril.sees(g23.miscounted, ""),
    tiril.sees(g23.miswrittenLow, ""),
    tiril.sees(g23.miswrittenMiddle, ""),
    tiril.sees(g23.miswrittenHigh, ""),
    tiril.sees(g24.fits, true),
    tiril.sees(g24.miscounted, ""),
    tiril.sees(g24.miswrittenLow, ""),
    tiril.sees(g24.miswrittenMiddle, ""),
    tiril.sees(g24.miswrittenHigh, ""),
    tiril.sees(g25.fits, true),
    tiril.sees(g25.miscounted, ""),
    tiril.sees(g25.miswrittenLow, ""),
    tiril.sees(g25.miswrittenMiddle, ""),
    tiril.sees(g25.miswrittenHigh, ""),
    tiril.sees(g26.fits, true),
    tiril.sees(g26.miscounted, ""),
    tiril.sees(g26.miswrittenLow, ""),
    tiril.sees(g26.miswrittenMiddle, ""),
    tiril.sees(g26.miswrittenHigh, ""),
  ];
});

/** A looser knitter gets fewer stitches for a sleeve of the same size. */
export const sizes = test("each knitter gets counts for her gauge", (t) => {
  const tiril = t.owner("Tiril");
  const hers = Swatch({ gauge: 26 });
  const ingunns = Swatch({ gauge: 22 });
  return [
    tiril.sees(hers.castOn, 72),
    tiril.sees(hers.last, 96),
    tiril.sees(hers.every, 8),
    tiril.sees(ingunns.castOn, 60),
    tiril.sees(ingunns.last, 82),
    tiril.sees(ingunns.every, 9),
  ];
});

/** The words and counts for a few rounds, worked out by hand. */
export const words = test("a round is told in repeats", (t) => {
  const tiril = t.owner("Tiril");
  const told = Swatch({ gauge: 26 });
  return [
    tiril.sees(
      told.hearts,
      "3\u00a0white, 5\u00a0rust, 3\u00a0white, 1\u00a0rust",
    ),
    tiril.sees(told.heartsLeadIn, 7),
    tiril.sees(told.checks, "bw"),
    tiril.sees(told.checksRepeats, 36),
    tiril.sees(told.checksLeadIn, 0),
  ];
});

/** A mistake is recorded in knitting order, counted from the round's start. */
export const mistakes = test("a mistake uses the round's other yarn", (t) => {
  const tiril = t.owner("Tiril");
  const told = Swatch({ gauge: 26 });
  return [
    tiril.sees(told.charted, "ww"),
    tiril.sees(told.swapped, "bb"),
    tiril.sees(told.mixed, "bw"),
    tiril.sees(told.firstStitch, 1),
    tiril.sees(told.lastStitch, 72),
    tiril.sees(told.firstOffset, 36),
    tiril.sees(told.lastOffset, -35),
  ];
});

/** The close-up shows blanks below round 1 and keeps the others in place. */
export const edges = test("rounds outside the chart stay blank", (t) => {
  const tiril = t.owner("Tiril");
  const told = Swatch({ gauge: 26 });
  return [
    tiril.sees(told.belowChart, "            bwbwbwbwbwbw"),
    tiril.sees(told.blankColors, "       #27476b"),
  ];
});
