/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A shared page that shows each person their own notebook, with a copy button. */

import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

type Notebook = InstanceRef<{ line: string }>;

interface State {
  mine?: PerUser<Notebook>;
}

const connect = handler<{ notebook: Notebook }, State>(({ notebook }, s) => {
  s.mine = notebook;
});

export default pattern((s: PatternState<State>) => ({
  connect: connect(s),
  [UI]: (
    <div>
      <p>The page is here.</p>
      {s.mine !== undefined && <p>My line: {s.mine.line}</p>}
      {s.mine !== undefined && <cf-copy-button text={s.mine.line} />}
    </div>
  ),
}));
