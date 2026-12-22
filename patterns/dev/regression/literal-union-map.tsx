// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Uses arrays whose callback returns one of two string literals. */

import {
  type Default,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type State = { votes: Default<number[], []> };

function verdicts(votes: number[]): string[] {
  const labels: string[] = votes.map((n) => (n > 1 ? "keep" : "drop"));
  return labels;
}

function entries(votes: number[]): { label: string }[] {
  return votes.map((n) => ({ label: n > 1 ? "keep" : "drop" }));
}

function extended(votes: number[]): string[] {
  const labels = votes.map((n) => (n > 1 ? "keep" : "drop"));
  return [...labels, "end"];
}

export default pattern((s: PatternState<State>) => {
  return {
    joined: s.votes.map((n) => (n > 1 ? "keep" : "drop")).join(","),
    first: s.votes.map((n) => (n > 1 ? "keep" : "drop")).at(0),
    mapped: s.votes.map((n) => (n > 1 ? "keep" : "drop"))
      .map((label) => `${label}!`).join(","),
    flat: s.votes.flatMap((n) => [n > 1 ? "keep" : "drop", "next"]).join(","),
    sorted: s.votes.map((n) => (n > 1 ? "keep" : "drop")).toSorted().join(","),
    assigned: verdicts(s.votes),
    records: entries(s.votes),
    spread: extended(s.votes),
  };
});
