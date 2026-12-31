// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Binds each control's values and events as compiled CFS views use them. */

import {
  type Default,
  handler,
  isUnavailable,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  taps: Default<number, 0>;
  removals: Default<number, 0>;
  picked: Default<string, "">;
  open: Default<boolean, false>;
  keys: Default<number, 0>;
  folds: Default<number, 0>;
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

const toggle = handler<{ expanded: boolean }, State>((event, state) => {
  state.open = event.expanded;
});

const press = handler<{ code: string }, State>((_, state) => {
  state.keys = state.keys + 1;
});

// The host declarations this directory is checked against type the toggle's
// event as a cell event, so this handler reads none of its data.
const fold = handler<Tap, State>((_, state) => {
  state.folds = state.folds + 1;
});

/** Fails once a key is pressed, to show what a view does with the failure. */
const untouched = (keys: number): string => {
  if (keys > 0) throw new Error("A key was pressed");
  return "none";
};

const Tile = pattern((state: PatternState<{ text: string }>) => ({
  [UI]: <p className="tile">Tile: {state.text}</p>,
}));

/** Shows display, keyboard and layout controls with a text for each event. */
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
      <cf-progress value={state.taps} max={4} />
      <cf-hover-reveal revealed={state.removals > 0}>
        <p>Message</p>
        <cf-button slot="actions">React</cf-button>
      </cf-hover-reveal>
      <cf-list-item
        label="Settings"
        description={state.picked}
        oncf-click={() => pick(state)({ label: "Settings" })}
      />
      <cf-list-item
        label="Details"
        expandable
        oncf-expand={toggle(state)}
      />
      <cf-text>Open: {state.open ? "yes" : "no"}</cf-text>
      <cf-keybind code="KeyK" ctrl preventDefault oncf-keybind={press(state)} />
      <cf-text>Keys: {state.keys}</cf-text>
      <p id="untouched">{untouched(state.keys)}</p>
      <p id="guarded">
        {isUnavailable(untouched(state.keys)) ? "failed" : "fine"}
      </p>
      <Tile text={untouched(state.keys)} />
      <cf-collapsible oncf-toggle={fold(state)}>
        <cf-text slot="trigger">More</cf-text>
        <p>Folded detail</p>
      </cf-collapsible>
      <cf-text>Folds: {state.folds}</cf-text>
      <cf-resizable-panel-group
        direction="horizontal"
        style="width: 400px; height: 40px"
      >
        <cf-resizable-panel defaultSize={25} minSize={10}>
          Left
        </cf-resizable-panel>
        <cf-resizable-handle />
        <cf-resizable-panel defaultSize={75}>Right</cf-resizable-panel>
      </cf-resizable-panel-group>
    </section>
  ),
}));

export default Controls;
