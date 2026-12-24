/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A notebook that a person keeps in a space of their own. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  line: PerSpace<Default<string, "">>;
}

const write = handler<{ text: string }, State>(({ text }, s) => {
  s.line = text;
});

export default pattern((s: PatternState<State>) => ({
  line: s.line,
  write: write(s),
  [UI]: <p>Notebook: {s.line}</p>,
}));
