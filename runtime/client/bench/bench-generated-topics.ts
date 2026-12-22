/**
 * Generates a Topics board with the measured shape of the team's board: its
 * counts, lengths and word repetition. All of the text is invented.
 */

import type { SnapshotTopic } from "./bench-topics-snapshot.ts";

/** Names this shape in benchmark records. Change it with any table below. */
export const generatedShape = "team-board-2026-12-21";

/** The share of values at or below each column of the tables. */
const shares = [
  ...[0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7, 0.8, 0.9],
  ...[0.95, 0.98, 0.99, 0.995, 0.998, 0.999, 1],
];

// Each table lists the value at each entry of `shares`, over 4,795 Topics
// with 15,619 live comments. Lengths are in UTF-16 units.
const counts = {
  comments: [0, 0, 0, 0, 0, 1, 2, 2, 4, 7, 11, 22, 36, 69, 123, 217, 513],
  links: [0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 4, 7, 12, 16, 25, 31, 72],
  mentions: [0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 2, 4, 5, 7, 10, 10, 174],
};
const lengths = {
  title: [
    ...[11, 56, 68, 76, 83, 90, 98, 106, 116, 133],
    ...[148, 170, 185, 199, 208, 215, 323],
  ],
  body: [
    ...[17, 597, 908, 1109, 1359, 1628, 1982, 2463, 3236, 4942],
    ...[7091, 12485, 16857, 20815, 31164, 38743, 72784],
  ],
  comment: [
    ...[6, 318, 446, 561, 679, 815, 986, 1206, 1521, 2160],
    ...[2888, 4095, 5653, 8689, 21691, 47802, 60859],
  ],
};

/**
 * Comment counts of the older discussions that recent replies bring back into
 * the Activity window, most recent first.
 */
const revived = [
  ...[9, 282, 124, 6, 4, 5, 5, 7, 4, 4, 4, 46, 15, 131, 39],
  ...[112, 12, 68, 35, 2, 4, 2, 2, 16, 1, 1, 2, 1, 87, 1],
];

/** The share of all words covered by the most frequent words, by rank. */
const vocabulary = {
  ranks: [1, 10, 100, 1000, 10000, 50000, 70897],
  shares: [0.059, 0.187, 0.414, 0.77, 0.967, 0.996, 1],
};

/** The same for the names on filings and comments. */
const names = { ranks: [1, 10, 2047], shares: [0.088, 0.281, 1] };

/** A repeatable stream of numbers from 0 up to 1. */
function random(seed: number) {
  let state = seed;
  return () => {
    state = (state + 0x6d2b79f5) | 0;
    let t = Math.imul(state ^ (state >>> 15), 1 | state);
    t = (t + Math.imul(t ^ (t >>> 7), 61 | t)) ^ t;
    return ((t ^ (t >>> 14)) >>> 0) / 4294967296;
  };
}

/** Interpolates on a logarithmic scale, which suits the long tails. */
function interpolate(x: number, xs: number[], ys: number[]) {
  const i = xs.findIndex((value) => x <= value);
  if (i <= 0) return ys[0];
  const part = (x - xs[i - 1]) / (xs[i] - xs[i - 1]);
  const [low, high] = [Math.log1p(ys[i - 1]), Math.log1p(ys[i])];
  return Math.round(Math.expm1(low + part * (high - low)));
}

/** Spells a distinct word for each rank, with shorter words ranked first. */
function word(rank: number) {
  // A discussion of this subject gives the search gestures a stable term.
  if (rank === 500) return "sqlite";
  let text = "";
  for (let n = rank; n > 0; n = Math.floor(n / 100)) {
    const digit = n % 100;
    text += "bcdfghjklmnprstvwxyz"[digit % 20] +
      "aeiou"[Math.floor(digit / 20)] + "lmnrst"[(digit * 7) % 6];
  }
  return text;
}

/** Spreads one sample per Topic evenly over a table, for any board size. */
function spread(index: number, step: number) {
  return ((index + 0.5) * step) % 1;
}

/** Numbered public Topics whose replies carry the order they were sent. */
export function generateTopics(length: number): SnapshotTopic[] {
  const next = random(length);
  const pick = (table: { ranks: number[]; shares: number[] }) =>
    interpolate(next(), [0, ...table.shares], [1, ...table.ranks]);
  const person = () => ({ name: "Author " + pick(names) });
  const text = (size: number) => {
    let result = "", line = 0;
    while (result.length < size) {
      result += word(pick(vocabulary));
      const end = result.length - line > 116;
      result += end ? "\n" : " ";
      if (end) line = result.length;
    }
    // The padding keeps the exact length where a cut ends on a separator.
    return result.slice(0, size).trim().padEnd(size, "x");
  };

  // Every third filing from the newest, so the window mixes ages.
  const older = new Map<number, number>();
  for (let i = 0; i < revived.length && 3 * i + 2 < length; i++) {
    older.set(length - 3 * i - 2, i);
  }
  return Array.from({ length }, (_, i) => {
    const number = i + 1;
    const activity = spread(i, 0.6180339887498949);
    const recent = older.get(number);
    const replies = recent === undefined
      ? interpolate(activity, shares, counts.comments)
      : revived[recent];
    // Busy discussions also collect more links.
    const links = interpolate(
      i % 5 < 3 ? activity : spread(i, 0.7548776662466927),
      shares,
      counts.links,
    );
    const citing = spread(i, 0.5698402909980532);
    const mentions = new Set<string>();
    const wanted = Math.min(
      interpolate(citing, shares, counts.mentions),
      Math.floor(i / 2),
    );
    while (mentions.size < wanted) {
      // Most references point at a filing shortly before this one.
      mentions.add("top/" + Math.ceil(i * (1 - next() ** 4) || 1));
    }
    return {
      numericId: number,
      id: "top/" + number,
      author: person(),
      confidentiality: "public",
      title: text(
        interpolate(spread(i, 0.8191725133961645), shares, lengths.title),
      ).replaceAll("\n", " "),
      body: text(
        interpolate(spread(i, 0.6710436067037893), shares, lengths.body),
      ),
      comments: Array.from({ length: replies }, (_, j) => ({
        author: person(),
        body: text(interpolate(next(), shares, lengths.comment)),
        sentAt: recent !== undefined && j === replies - 1
          ? revived.length - recent
          : 0,
      })),
      links: Array.from({ length: links }, (_, j) => ({
        url: "https://example.org/meetings/notes/" +
          String(number * 100 + j).padStart(11, "0"),
        kind: "pr",
        label: "",
        addedBy: person(),
      })),
      mentions: [...mentions],
    };
  });
}
