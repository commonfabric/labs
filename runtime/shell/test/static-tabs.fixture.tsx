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

interface TabState {
  text: string;
  count: PerSession<Default<number, 0>>;
}
const increment = handler<void, { count: PerSession<Default<number, 0>> }>(
  (_, s) => {
    s.count += 1;
  },
);
export const Tab = pattern((s: PatternState<TabState>) => ({
  [UI]: (
    <button type="button" onClick={increment(s)}>
      {s.text} {s.count}
    </button>
  ),
}));

export const Tabs = pattern((_s: PatternState<{ title?: string }>) => ({
  [UI]: (
    <div>
      {["Steps", "Topics", "PRs", "Steps"].map((t) => <Tab text={t} />)}
    </div>
  ),
}));
export default Tabs;
