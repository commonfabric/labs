/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A counter that can write through the containing pattern's value field. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type CounterState = {
  value: Default<number, 0>;
  step: Default<number, 1>;
  min?: number;
  max?: number;
};

/** A shared value, step, optional limits and display label. */
export type CounterInput = CounterState & { label: Default<string, "Count"> };

// deno-lint-ignore ban-types -- A counter action takes an empty event.
type Click = {};

function clamp(
  value: number,
  min: number | undefined,
  max: number | undefined,
): number {
  if (min !== undefined && value < min) return min;
  if (max !== undefined && value > max) return max;
  return value;
}

const increment = handler<Click, CounterState>((_, s) => {
  s.value = clamp(s.value + s.step, s.min, s.max);
});
const decrement = handler<Click, CounterState>((_, s) => {
  s.value = clamp(s.value - s.step, s.min, s.max);
});
const reset = handler<Click, CounterState>((_, s) => {
  s.value = clamp(0, s.min, s.max);
});

/** Steps a shared value and clamps each change, including reset. */
export const Counter = pattern((s: PatternState<CounterInput>) => {
  const atMin = s.min !== undefined && s.value <= s.min;
  const atMax = s.max !== undefined && s.value >= s.max;
  const up = increment(s);
  const down = decrement(s);
  const zero = reset(s);
  return {
    name: `${s.label}: ${s.value}`,
    value: s.value,
    atMin,
    atMax,
    increment: up,
    decrement: down,
    reset: zero,
    [UI]: (
      <section style="display:grid;justify-items:center;gap:0.5rem;padding:0.75rem">
        <span>{s.label}</span>
        <div style="font-size:2.5rem;font-weight:bold;font-variant-numeric:tabular-nums">
          {s.value}
        </div>
        <div style="display:flex;gap:0.5rem">
          <button type="button" disabled={atMin} onClick={() => down({})}>
            −
          </button>
          <button type="button" onClick={() => zero({})}>Reset</button>
          <button type="button" disabled={atMax} onClick={() => up({})}>
            +
          </button>
        </div>
      </section>
    ),
  };
});

export default Counter;
