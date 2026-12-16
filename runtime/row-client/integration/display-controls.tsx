// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Binds each display control's values and events as compiled views use them. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  taps: Default<number, 0>;
  removals: Default<number, 0>;
  picked: Default<string, "">;
}

// deno-lint-ignore ban-types -- A chip's events carry no data.
type Tap = {};

const tap = handler<Tap, State>((_, state) => {
  state.taps = state.taps + 1;
});

const remove = handler<Tap, State>((_, state) => {
  state.removals = state.removals + 1;
});

const pick = handler<{ label: string }, State>((event, state) => {
  state.picked = event.label;
});

/** Shows a heading, two texts, a separator, a chip and a list item. */
export const Controls = pattern((state: PatternState<State>) => ({
  [UI]: (
    <section>
      <cf-heading level={2} noMargin>Controls</cf-heading>
      <cf-text
        variant="caption"
        tone={state.taps > 0 ? "success" : "muted"}
        block
      >
        Taps: {state.taps}
      </cf-text>
      <cf-separator orientation="horizontal" />
      <cf-chip
        label="Alice"
        color="primary"
        interactive
        removable
        oncf-click={tap(state)}
        oncf-remove={remove(state)}
      />
      <cf-text>Removals: {state.removals}</cf-text>
      <cf-list-item
        label="Settings"
        description={state.picked}
        oncf-click={pick(state)}
      />
    </section>
  ),
}));

export default Controls;
