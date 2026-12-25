// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Tests a choice between a row and nothing where the type does not name the list. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

interface Task {
  title: string;
  done: Default<boolean, false>;
}

type State = {
  open: Default<Task[], []>;
  closed: Default<Task[], []>;
  notes: Default<{ text: string; hidden: boolean }[], []>;
};

/** Renames the tasks of the first list that are done. */
const rename = handler<{ title: string }, State>(({ title }, s) => {
  for (const task of s.open) {
    const chosen = task.done ? task : undefined;
    if (chosen !== undefined) chosen.title = title;
  }
});

export default pattern((s: PatternState<State>) => ({
  rename: rename(s),
  after: s.open.map((task) => task.done ? undefined : task).map((task) => ({
    text: task ? task.title : "done",
  })),
  before: s.open.map((task) => task.done ? task : undefined).map((task) => ({
    text: task ? task.title : "open",
  })),
  nullable: s.open.map((task) => task.done ? null : task).map((task) => ({
    text: task ? task.title : "done",
  })),
  notes: s.notes.map((note) => note.hidden ? undefined : note).map((note) => ({
    text: note ? note.text : "hidden",
  })),
  second: s.closed.map((task) => task.done ? task : undefined).map((
    task,
  ) => ({
    text: task?.title ?? "open",
  })),
}));
