// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A page that shows 20 rows of a long list, for `deno task bench-pages`. One
 * button changes a row that everybody sees, the other a count that only the
 * person who presses it sees.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

interface Task {
  title: string;
  marks: Default<number, 0>;
}

interface State {
  tasks: Default<Task[], []>;
  /** The page shows this count to its owner only. */
  presses: PerUser<Default<number, 0>>;
}

const addHundred = handler<{ prefix: string }, State>(({ prefix }, s) => {
  for (let n = 1; n <= 100; n += 1) s.tasks.push({ title: `${prefix}.${n}` });
});

const mark = handler<{ task: Task }, State>(({ task }, s) => {
  if (s.tasks.includes(task)) task.marks += 1;
});

const press = handler<void, State>((_, s) => {
  s.presses += 1;
});

/** Shows the first 20 tasks of the list. */
export default pattern((s: PatternState<State>) => {
  const markTask = mark(s);
  return {
    name: "Long list",
    addHundred: addHundred(s),
    presses: s.presses,
    [UI]: (
      <main style="display:grid;gap:1rem;padding:1rem">
        <h2>Long list</h2>
        <button type="button" aria-label="Count for me" onClick={press(s)}>
          Pressed {s.presses} times
        </button>
        <ul style="display:grid;gap:0.5rem;padding:0">
          {s.tasks.slice(0, 20).map((task) => (
            <li style="display:flex;gap:0.5rem">
              <button
                type="button"
                aria-label={`Mark ${task.title}`}
                data-pending-group={task.title}
                data-pending-text={`${task.title}: ${task.marks + 1}`}
                onClick={() => markTask({ task })}
              >
                +
              </button>
              <span data-pending-output={task.title}>
                {`${task.title}: ${task.marks}`}
              </span>
            </li>
          ))}
        </ul>
      </main>
    ),
  };
});
