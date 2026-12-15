// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Switches a live increment button with a checkbox. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

type State = { count: Default<number, 0>; showButton: Default<boolean, true> };

const toggle = handler<Click, State>((_, s) => {
  s.showButton = !s.showButton;
});

const increment = handler<Click, State>((_, s) => {
  if (s.showButton) s.count += 1;
});

export default pattern((s: PatternState<State>) => ({
  name: "TEST: ifElse with simple cell - WORKING",
  count: s.count,
  showButton: s.showButton,
  [UI]: (
    <section style="padding:1rem">
      <h3>Conditional button</h3>
      <p role="status">{`Current count: ${s.count}`}</p>
      <cf-checkbox role="checkbox" checked={s.showButton} onClick={toggle(s)}>
        Show button
      </cf-checkbox>
      {s.showButton
        ? (
          <button type="button" onClick={increment(s)}>
            Increment (WORKING with ifElse)
          </button>
        )
        : <p role="note">Button hidden by ifElse condition</p>}
    </section>
  ),
}));
