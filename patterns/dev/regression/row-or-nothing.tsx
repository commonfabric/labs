// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Tests a choice between a row and nothing where the type does not name the list. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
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
  [UI]: (
    <section>
      <ul role="group" aria-label="After">
        {s.open.map((task) => {
          const chosen = task.done ? undefined : task;
          return <li>{chosen ? chosen.title : "done"};</li>;
        })}
      </ul>
      <ul role="group" aria-label="Before">
        {s.open.map((task) => {
          const chosen = task.done ? task : undefined;
          return <li>{chosen ? chosen.title : "open"};</li>;
        })}
      </ul>
      <ul role="group" aria-label="Nullable">
        {s.open.map((task) => {
          const chosen = task.done ? null : task;
          return <li>{chosen ? chosen.title : "done"};</li>;
        })}
      </ul>
      <ul role="group" aria-label="Notes">
        {s.notes.map((note) => {
          const chosen = note.hidden ? undefined : note;
          return <li>{chosen ? chosen.text : "hidden"};</li>;
        })}
      </ul>
      <ul role="group" aria-label="Second">
        {s.closed.map((task) => {
          const chosen = task.done ? task : undefined;
          return <li>{chosen ? chosen.title : "open"};</li>;
        })}
      </ul>
    </section>
  ),
}));
