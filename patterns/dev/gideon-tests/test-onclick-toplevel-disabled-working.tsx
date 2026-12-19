// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Disables a top-level counter while either flag is set. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

type State = {
  count: Default<number, 0>;
  pending: Default<boolean, false>;
  isProcessing: Default<boolean, false>;
};

const togglePending = handler<Click, State>((_, s) => {
  s.pending = !s.pending;
});

const toggleProcessing = handler<Click, State>((_, s) => {
  s.isProcessing = !s.isProcessing;
});

const increment = handler<Click, State>((_, s) => {
  if (s.pending || s.isProcessing) return;
  s.count += 1;
});

export default pattern((s: PatternState<State>) => {
  const disabled = s.pending || s.isProcessing;
  return {
    name: "TEST: Top-level button - WORKING",
    count: s.count,
    pending: s.pending,
    isProcessing: s.isProcessing,
    disabled,
    [UI]: (
      <section style="padding:1rem">
        <h3>Top-level button with a disabled state</h3>
        <p role="status">{`Current count: ${s.count}`}</p>
        <cf-checkbox
          role="checkbox"
          checked={s.pending}
          onClick={togglePending(s)}
        >
          Simulate pending state
        </cf-checkbox>
        <cf-checkbox
          role="checkbox"
          checked={s.isProcessing}
          onClick={toggleProcessing(s)}
        >
          Simulate processing state
        </cf-checkbox>
        <button type="button" disabled={disabled} onClick={increment(s)}>
          {s.pending ? "Processing..." : "Increment (WORKING)"}
        </button>
      </section>
    ),
  };
});
