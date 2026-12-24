import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Wish,
} from "@commonfabric/pattern-language";

interface State {
  count: Default<number, 0>;
  name?: Wish<string, "home", "title">;
}

const add = handler<void, Pick<State, "count">>((_, s) => {
  s.count += 1;
});

export const Note = pattern((s: PatternState<State>) => ({
  add: add(s),
  title: s.name ?? "No name",
}));
