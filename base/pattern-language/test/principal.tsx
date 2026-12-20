/** Verifies a typed principal event by comparing it with its authenticated issuer. */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  title: PerSpace<Default<string, "Title">>;
}

const choose = handler<{ value: Principal }, State>(({ value }, s, ctx) => {
  s.title = value === ctx.issuer ? "matched" : "other";
});

export const App = pattern((s: PatternState<State>, ctx) => ({
  [UI]: (
    <div>
      <cf-principal value={ctx.viewer} />
      <cf-principal-input oncf-change={choose(s)} />
      <span>{s.title}</span>
    </div>
  ),
}));
