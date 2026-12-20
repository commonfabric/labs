/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A single button exposes the same count through a declared output. */

import {
  type Default,
  handler,
  type JSX,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

/** Starting value supplied by the caller. */
interface Input {
  /** Current count, initially zero if omitted. */
  value: Default<number, 0>;
}

// deno-lint-ignore ban-types -- The count comes entirely from the pattern.
type Click = {};

/** The public counter contract. */
export interface Output {
  /** Fixed label independent of the current count. */
  name: string;

  /** Number shown on the button. */
  value: number;

  /** Button labeled with the current count. */
  [UI]: JSX.Element;

  /** Adds one to the displayed number. */
  increment: Verb<Click>;
}

const increment = handler<Click, Input>((_, s) => {
  s.value = s.value + 1;
});

/** Counts activations of the button and direct increments together. */
export const OutputSchema = pattern<Input, Output>((s: PatternState<Input>) => {
  const add = increment(s);
  return {
    name: "pattern output issue",
    value: s.value,
    increment: add,
    [UI]: <button type="button" onClick={() => add({})}>{s.value}</button>,
  };
});

export default OutputSchema;
