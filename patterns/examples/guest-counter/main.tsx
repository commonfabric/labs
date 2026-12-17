/** Binds a sandboxed increment button to a native counter. */

import {
  type Default,
  guest,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import type { CounterContract } from "./contract.ts";

/** One count shared by everyone in the space. */
type State = { count: PerSpace<Default<number, 0>> };

const CounterPad = guest<CounterContract>({
  document: "./index.html",
  script: "./guest.js",
});

const increment = handler<{ by: number }, State>(({ by }, s) => {
  s.count = s.count + by;
});

const reset = handler<void, State>((_, s) => {
  s.count = 0;
});

/** Exposes both verbs and keeps the reset control outside the guest. */
export default pattern((s: PatternState<State>) => ({
  count: s.count,
  increment: increment(s),
  reset: reset(s),
  [TITLE]: "Guest counter",
  [UI]: (
    <cf-theme>
      <p role="status" aria-label="Count">{s.count}</p>
      <button type="button" onClick={reset(s)}>Reset</button>
      <CounterPad count={s.count} onIncrement={increment(s)} />
    </cf-theme>
  ),
}));
