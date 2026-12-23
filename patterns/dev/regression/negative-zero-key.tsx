// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Keeps a negative zero as zero in a `Set` element and a `Map` key. */

import {
  type Default,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

type State = { value: Default<number, 1> };

/** Division is the only operation here that shows the sign of a zero. */
function positive(values: readonly number[]): boolean[] {
  return values.map((value) => 1 / value > 0);
}

function fromList(zero: number): boolean[] {
  return positive([...new Set([zero, 0])]);
}

function added(zero: number): boolean[] {
  const values = new Set<number>();
  values.add(zero);
  return positive([...values]);
}

function mapped(zero: number): boolean[] {
  const values = new Map<number, number>();
  values.set(zero, zero);
  return [...positive([...values.keys()]), ...positive([...values.values()])];
}

function untouched(zero: number): boolean[] {
  const values = new Set<number>();
  values.add(zero);
  return positive([zero]);
}

export default pattern((s: PatternState<State>) => ({
  fromList: fromList(-0 * s.value),
  added: added(-0 * s.value),
  mapped: mapped(-0 * s.value),
  untouched: untouched(-0 * s.value),
}));
