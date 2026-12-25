// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Task {
  order: number;
  presses: number;
}
interface Tasks {
  tasks: Default<Task[], []>;
}

const add = handler<void, Tasks>((_, s) => {
  s.tasks.push({ order: s.tasks.length + 1, presses: 0 });
});

const press = handler<{ task: Task }, Tasks>(({ task }) => {
  task.presses += 1;
});

/** A list whose newest row comes first, so that a new row moves the others. */
export default pattern((s: PatternState<Tasks>) => {
  const count = press(s);
  return {
    [UI]: (
      <section>
        <button type="button" onClick={add(s)}>Add</button>
        {s.tasks.toSorted((a, b) => b.order - a.order).map((task) => (
          <div>
            <p>Task {task.order}: {task.presses}</p>
            <button type="button" onClick={() => count({ task })}>
              Press {task.order}
            </button>
          </div>
        ))}
      </section>
    ),
  };
});
