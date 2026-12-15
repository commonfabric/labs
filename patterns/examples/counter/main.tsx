/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Shows how two buttons and two public verbs share one value. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type Input = { value: Default<number, 0> };

// deno-lint-ignore ban-types -- Both buttons send an empty event.
type Click = {};

function ordinal(n: number): string {
  if (n % 10 === 1 && n % 100 !== 11) return `${n}st`;
  if (n % 10 === 2 && n % 100 !== 12) return `${n}nd`;
  if (n % 10 === 3 && n % 100 !== 13) return `${n}rd`;
  return `${n}th`;
}

const increment = handler<Click, Input>((_, s) => {
  s.value = s.value + 1;
});

const decrement = handler<Click, Input>((_, s) => {
  s.value = s.value - 1;
});

/** Counts in either direction and displays the ordinal beside the number. */
export const Counter = pattern((s: PatternState<Input>) => {
  const up = increment(s);
  const down = decrement(s);
  return {
    name: `Counter: ${s.value}`,
    value: s.value,
    increment: up,
    decrement: down,
    [UI]: (
      <section style="display:grid;justify-items:center;gap:1rem;padding:2rem">
        <h2>Simple Counter</h2>
        <div style="font-size:3rem;font-weight:bold;font-variant-numeric:tabular-nums">
          {s.value}
        </div>
        <div id="counter-result" role="status">
          Counter is the {ordinal(s.value)} number
        </div>
        <div style="display:flex;gap:0.5rem">
          <button type="button" id="counter-decrement" onClick={down}>
            - Decrement
          </button>
          <button type="button" id="counter-increment" onClick={() => up({})}>
            + Increment
          </button>
        </div>
      </section>
    ),
  };
});

export default Counter;
