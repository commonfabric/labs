// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

type Change = { stepId: string; status: "open" | "done"; note?: string };
type State = { message: Default<string, ""> };

const change = handler<Change, State>(({ stepId, status, note }, s) => {
  s.message = stepId + " " + status + " " + (note ?? "none");
});

export const Controls = pattern((s: PatternState<{ set: Verb<Change> }>) => ({
  [UI]: (
    <div>
      <button
        type="button"
        onClick={() => s.set({ stepId: "s1", status: "open" })}
      >
        Open
      </button>
      <button
        type="button"
        onClick={() => s.set({ stepId: "s2", status: "done", note: "ok" })}
      >
        Done
      </button>
    </div>
  ),
}));

export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <section>
      <Controls set={change(s)} />
      <p>{s.message}</p>
    </section>
  ),
}));
