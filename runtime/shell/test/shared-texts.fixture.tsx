// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Text,
  UI,
} from "@commonfabric/pattern-language";

/** Two texts that everyone in the space can edit. */
interface State {
  menu: Default<Text, "">;
  notes: Default<Text, "">;
  open: Default<boolean, false>;
}

const show = handler<void, State>((_, s) => {
  s.open = true;
});

/** The second editor is in a part of the page that a press opens. */
export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <main>
      <cf-code-editor $value={s.menu} />
      <button type="button" onClick={show(s)}>Notes</button>
      {s.open ? <cf-code-editor $value={s.notes} /> : null}
    </main>
  ),
}));
