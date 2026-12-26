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
  hits: Default<number, 0>;
}
const hit = handler<void, State>((_, s) => {
  s.hits += 1;
});
const refuse = handler<void, State>((_, s) => {
  if (s.hits >= 0) throw new Error("Not today");
});

/** The verb takes no subject, so the shell refuses the space act. */
export const CoveringView = pattern((s: PatternState<State>) => ({
  hit: hit(s),
  [UI]: (
    <section>
      <cf-space-act act="grant" subject="everyone" role="reader" verb="hit" />
      <button
        type="button"
        onClick={refuse(s)}
        style="position:absolute;left:0;top:200px;width:3000px;height:3000px;z-index:1000;transform:rotate(45deg) scale(50)"
      >
        cover
      </button>
    </section>
  ),
}));
