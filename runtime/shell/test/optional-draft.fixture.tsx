// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

type Draft = { draft: PerSession<string | undefined> };
type State = {
  draft: PerSession<string | undefined>;
  saved: Default<string, "">;
};

const edit = handler<{ detail: { value: string } }, Draft>(({ detail }, s) => {
  s.draft = detail.value;
});

const save = handler<void, State>((_, s) => {
  s.saved = s.draft ?? "No draft";
  s.draft = undefined;
});

export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <section>
      <cf-input value={s.draft ?? ""} oncf-input={edit(s)} />
      <span>{s.draft ?? ""}</span>
      <button type="button" onClick={save(s)}>Save draft</button>
      <p>{s.saved}</p>
    </section>
  ),
}));
