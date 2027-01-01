import {
  agent,
  type Default,
  handler,
  once,
  pattern,
  type PatternState,
  type Wish,
} from "@commonfabric/pattern-language";

interface State {
  alias?: Wish<string, "home", "alias">;
  tasks: Default<{ text: string }[], []>;
  signed: Default<{ note: string }[], []>;
}

const one = handler<void, State>((_, s) => {
  s.tasks.push({ text: "one" });
});
const all = handler<void, State>((_, s) => {
  for (const text of ["a", "b", "c"]) s.tasks.push({ text });
});
const clear = handler<void, State>((_, s) => {
  for (const task of s.tasks) s.tasks.remove(task);
});
const sign = handler<{ text: string }, State>(({ text }, s) => {
  s.signed.push({ note: `${text} by ${s.alias ?? "nobody"}` });
});

/**
 * Runs an agent for each task. The handler of one more call, which is due with
 * three tasks, reads the Home of the instance's creator.
 */
export const Tasks = pattern((s: PatternState<State>) => ({
  one: one(s),
  all: all(s),
  clear: clear(s),
  sign: sign(s),
  signed: once(
    sign(s),
    s.tasks.length > 2 ? { text: "all" } : undefined,
    "all",
  ).pending,
  runs: s.tasks.map((task) => ({
    pending: agent<string>({ prompt: task.text }).pending,
  })),
}));
