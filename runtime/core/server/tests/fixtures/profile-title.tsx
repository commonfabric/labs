import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type Wish,
} from "@commonfabric/pattern-language";

interface State {
  count: Default<number, 0>;
  profile?: Wish<InstanceRef<{ title: string }>, "home", "profile">;
}

const add = handler<void, Pick<State, "count">>((_, s) => {
  s.count += 1;
});

export const Note = pattern((s: PatternState<State>) => ({
  add: add(s),
  title: `${s.profile?.title ?? "No name"} ${s.count}`,
}));
