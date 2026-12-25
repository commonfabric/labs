import {
  type Cfc,
  type CurrentPrincipal,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  items: Default<{ title: string }[], []>;
  presses: Default<number, 0>;
  // Only the person who made the instance may write this field. The rows of
  // such a list are the ones that a branch keeps in its own log.
  owned: Cfc<Default<string, "o">, { ownerPrincipal: CurrentPrincipal }>;
  draft: PerSession<Default<string, "">>;
};

const add = handler<void, State>((_, s) => {
  s.presses = s.presses + 1;
  s.owned = `${s.owned}+`;
  s.items.push({ title: "row" });
});

export default pattern((s: PatternState<State>) => ({
  add: add(s),
  text: `presses ${s.presses}, owned ${s.owned}, rows ${s.items.length}`,
  [UI]: (
    <main>
      <p>
        presses {s.presses}, owned {s.owned}, rows {s.items.length}
        {s.draft}
      </p>
      <button onClick={add(s)}>Add here</button>
    </main>
  ),
}));
