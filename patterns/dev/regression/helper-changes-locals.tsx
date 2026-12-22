// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Calls functions that change only their own locals from derived values. */

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = { words: Default<string[], []> };

function joined(words: readonly string[]): string {
  let text = "";
  for (const word of words) {
    text += word.slice(0, 1);
  }
  return text;
}

function fill(target: string[], words: readonly string[]): void {
  for (const word of words) {
    target.push(word + "!");
  }
}

function marked(words: readonly string[]): string[] {
  const out: string[] = [];
  fill(out, words);
  return out;
}

function counts(words: readonly string[]): string[] {
  const seen = new Map<string, number>();
  words.forEach((word) => {
    seen.set(word, (seen.get(word) ?? 0) + 1);
  });
  return [...seen].map(([word, count]) => word + String(count));
}

const longest = (words: readonly string[]): number => {
  let most = 0;
  for (const word of words) {
    if (word.length > most) {
      most = word.length;
    }
  }
  return most;
};

export default pattern((s: PatternState<State>) => {
  const all = s.words.map((word) => word);
  return {
    joined: joined(all),
    marked: marked(all),
    counts: counts(all),
    longest: longest(all),
    [UI]: <p>{joined(all)} {longest(all)}</p>,
  };
});
