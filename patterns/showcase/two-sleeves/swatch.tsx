/**
 * A swatch for the tests: the sweater's chart knit at one gauge, with every
 * round compared to the chart. A list of failing rounds is empty when all are
 * right.
 */

import {
  type Default,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

import type { SleeveChart } from "./chart.ts";
import {
  castOn,
  charted,
  increaseEvery,
  isIncrease,
  leadIn,
  leadOut,
  offsetOf,
  phrase,
  repeats,
  rowsFrom,
  runs,
  spoken,
  stitchesIn,
  stitchNumber,
  swapped,
  yarnAt,
} from "./knitting.ts";
import { ink, paint, paintRows, shadeOf } from "./yarn.ts";

type Input = { chart: SleeveChart; gauge: Default<number, 26> };

/**
 * Every stitch of a round in knitting order, straight from the chart. It lays
 * the chart's twelve stitches end to end, from the middle stitch onward, and
 * cuts the round out where its first stitch lies.
 */
function wholeRound(size: number, repeat: string): string {
  const twelve = repeat.split("").map((_, i) => yarnAt(repeat, -i)).join("");
  const start = (12 - size / 2 % 12) % 12;
  return twelve.repeat(10).slice(start, start + size);
}

/** The stitches that a knitter makes by following the written round. */
function followed(size: number, repeat: string): string {
  const motif = phrase(size, repeat);
  return motif.slice(motif.length - leadIn(size, repeat)) +
    motif.repeat(repeats(size, repeat)) +
    motif.slice(0, leadOut(size, repeat));
}

/** Whether a round has twelve stitches and mirrors around the middle one. */
function mirrored(repeat: string): boolean {
  return repeat.length === 12 &&
    [1, 2, 3, 4, 5].every((n) => yarnAt(repeat, n) === yarnAt(repeat, -n));
}

/** Whether a round has at most two yarns and no strand past five stitches. */
function knittable(repeat: string): boolean {
  const yarns = ["w", "b", "r"].filter((yarn) => repeat.includes(yarn));
  return yarns.length === 1 ||
    yarns.length === 2 &&
      runs(repeat.repeat(3)).every((run) => run.length <= 5);
}

/** Whether the seven colors and the shade of a round match its stitches. */
function painted(repeat: string): boolean {
  return paint(repeat) ===
    [0, 1, 2, 3, 4, 5, 6].map((n) => ink(yarnAt(repeat, n))).join("") +
      shadeOf(repeat);
}

/** Whether a round has as many new stitches as its increases say. */
function counted(gauge: number, round: number): boolean {
  return stitchesIn(gauge, round) - stitchesIn(gauge, round - 1) ===
    (isIncrease(gauge, round) ? 2 : 0);
}

/** Whether the sleeve is about 27.5 cm around at the cuff and 37 at the top. */
function fits(gauge: number): boolean {
  return Math.abs(castOn(gauge) / gauge * 10 - 27.5) < 3 &&
    Math.abs(stitchesIn(gauge, 108) / gauge * 10 - 37) < 0.5;
}

/** Whether the written round gives the stitches on the chart. */
function written(size: number, repeat: string): boolean {
  return followed(size, repeat) === wholeRound(size, repeat);
}

/**
 * Knits the whole chart at one gauge. The fields from `hearts` on are fixed
 * examples, so that a test can state what a knitter should read.
 */
export default pattern((s: PatternState<Input>) => {
  const size = castOn(s.gauge);
  return {
    rounds: s.chart.length,
    numbers: s.chart.toSorted((a, b) => a.number - b.number)
      .map((r) => `${r.number}`).join(" "),
    lopsided: s.chart.map((r) => mirrored(r.repeat) ? "" : `${r.number} `)
      .join(""),
    unknittable: s.chart.map((r) => knittable(r.repeat) ? "" : `${r.number} `)
      .join(""),
    miscolored: s.chart.map((r) => painted(r.repeat) ? "" : `${r.number} `)
      .join(""),
    miscounted: s.chart.map((r) =>
      counted(s.gauge, r.number) ? "" : `${r.number} `
    ).join(""),
    // One query cannot compare all 108 rounds within its limit.
    miswrittenLow: s.chart.filter((r) => r.number <= 36).map((r) =>
      written(stitchesIn(s.gauge, r.number), r.repeat) ? "" : `${r.number} `
    ).join(""),
    miswrittenMiddle: s.chart.filter((r) => r.number > 36 && r.number <= 72)
      .map((r) =>
        written(stitchesIn(s.gauge, r.number), r.repeat) ? "" : `${r.number} `
      ).join(""),
    miswrittenHigh: s.chart.filter((r) => r.number > 72).map((r) =>
      written(stitchesIn(s.gauge, r.number), r.repeat) ? "" : `${r.number} `
    ).join(""),
    fits: fits(s.gauge),
    castOn: size,
    last: stitchesIn(s.gauge, 108),
    every: increaseEvery(s.gauge),
    hearts: spoken(phrase(size, "rwwwrrrrrwww")),
    heartsLeadIn: leadIn(size, "rwwwrrrrrwww"),
    checks: phrase(size, "bwbwbwbwbwbw"),
    checksRepeats: repeats(size, "bwbwbwbwbwbw"),
    checksLeadIn: leadIn(size, "bwbwbwbwbwbw"),
    charted: charted("bwwwbbwbbwww", 4, 3),
    swapped: swapped("bwwwbbwbbwww", 4, 3),
    mixed: swapped("bwwwbbwbbwww", 3, 2),
    firstStitch: stitchNumber(size, 36),
    lastStitch: stitchNumber(size, -35),
    firstOffset: offsetOf(size, 1),
    lastOffset: offsetOf(size, 72),
    belowChart: rowsFrom("bwbwbwbwbwbw", 0, 2),
    blankColors: paintRows(rowsFrom("bwbwbwbwbwbw", 0, 2)).slice(49, 63),
  };
});
