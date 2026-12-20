// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  expanded: Default<boolean, false>;
  items: Default<{ title: string }[], []>;
}

const expand = handler<void, State>((_, state) => {
  state.expanded = true;
});

export const Note = pattern((s: PatternState<{ title: string }>) => ({
  [UI]: <cf-markdown content={s.title} />,
}));

export const Caption = pattern((s: PatternState<{ title: string }>) => ({
  [UI]: <p>{s.title}</p>,
}));

export const Label = pattern((s: PatternState<{ title: string }>) => ({
  [UI]: <strong>{s.title}</strong>,
}));

export const Legend = pattern((s: PatternState<{ title: string }>) => ({
  [UI]: <aside>{Label({ title: s.title })[UI]}</aside>,
}));

export const Panel = pattern((state: PatternState<State>) => ({
  grow: expand(state),
  [UI]: (
    <section style="--accent: #22c55e; color: var(--accent); display: grid; grid-template-columns: 1fr; font-family: 'Avenir Next', system-ui; border: 1px solid #ddd; width: calc(100% - 20px)">
      {Note({ title: "## Measurements" })[UI]}
      {Legend({ title: "Scale" })[UI]}
      {Caption({ title: "Progress" })[UI]}
      <button type="button" onClick={expand(state)}>Grow</button>
      {state.expanded
        ? <div style="width: 65%; background-color: #22c55e">Meter</div>
        : <div style="width: 15%; background-color: #eee">Meter</div>}
      <ul>{state.items.map((item) => <li>{item.title}</li>)}</ul>
    </section>
  ),
}));
