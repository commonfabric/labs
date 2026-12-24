import {
  type Default,
  handler,
  isUnavailable,
  pattern,
  type PatternState,
  type Wish,
} from "@commonfabric/pattern-language";

interface State {
  count: Default<number, 0>;
  name?: Wish<string, "home", "title">;
  signer: Wish<string, "home", "title">;
  size: Wish<number, "home", "title">;
}

const add = handler<void, Pick<State, "count">>((_, s) => {
  s.count += 1;
});

const sign = handler<void, Pick<State, "count" | "signer">>((_, s) => {
  if (s.signer === "Ada") s.count += 1;
});

const measure = handler<void, Pick<State, "count" | "size">>((_, s) => {
  s.count += s.size;
});

export const Note = pattern((s: PatternState<State>) => ({
  add: add(s),
  sign: sign(s),
  measure: measure(s),
  title: s.name ?? "No name",
  size: isUnavailable(s.size) ? "Unknown" : `${s.size}`,
}));
