// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Two independent counters whose page can remove the first during a press. */

import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

type Counter = InstanceRef<{ value: number }>;

interface State {
  left: Counter;
  right: Counter;
  visible: PerSession<Default<boolean, true>>;
}

const hide = handler<void, Pick<State, "visible">>((_, s) => {
  s.visible = false;
});

/** The right counter stays mounted while the left one closes. */
export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <section>
      <h2>Counters</h2>
      <button type="button" onClick={hide(s)}>Hide first</button>
      {s.visible && <div id="left">{s.left}</div>}
      <div id="right">{s.right}</div>
    </section>
  ),
}));
