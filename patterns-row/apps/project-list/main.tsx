/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A shared checklist with numbered additions and row-specific actions. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** A project's row reference stays stable when its completion changes. */
export interface ProjectItem {
  /** Label shown beside the checkbox. */
  title: string;

  /** Whether the project is complete. */
  done: boolean;
}

/** The ordered projects a parent can supply. */
export type ProjectListInput = { items: Default<ProjectItem[], []> };

/** Appends a supplied title or numbers a new project by list length. */
export const addItem = handler<{ title?: string }, ProjectListInput>((e, s) => {
  const title = e.title ?? `Project ${s.items.length + 1}`;
  s.items.push({ title, done: false });
});

/** Toggles a project by position, ignoring an index outside the list. */
export const toggleItem = handler<{ index: number }, ProjectListInput>(
  ({ index }, s) => {
    if (index < 0 || index >= s.items.length) return;
    const item = s.items.find((_, position) => position === index);
    if (item !== undefined) item.done = !item.done;
  },
);

/** Acts on the rendered project even when another row moves. */
export const toggleRow = handler<{ item: ProjectItem }, ProjectListInput>(
  ({ item }, s) => {
    if (s.items.includes(item)) item.done = !item.done;
  },
);

const removeItem = handler<{ item: ProjectItem }, ProjectListInput>(
  ({ item }, s) => {
    if (s.items.includes(item)) s.items.remove(item);
  },
);

/** Shows the list in insertion order and addresses each control by row. */
export const ProjectList = pattern((s: PatternState<ProjectListInput>) => {
  const add = addItem(s);
  const toggle = toggleRow(s);
  const remove = removeItem(s);
  return {
    name: "Project List",
    items: s.items,
    titles: s.items.map((item) => item.title),
    completed: s.items.map((item) => item.done),
    add,
    toggle,
    toggleItem: toggleItem(s),
    remove,
    [UI]: (
      <section style="max-width:25rem;display:grid;gap:0.5rem">
        {s.items.map((item) => (
          <div style="display:flex;align-items:center;gap:0.5rem">
            <cf-checkbox
              role="checkbox"
              aria-label={item.done
                ? `Reopen ${item.title}`
                : `Complete ${item.title}`}
              checked={item.done}
              onClick={() => toggle({ item })}
            />
            <span style="flex:1">{item.title}</span>
            <button
              type="button"
              aria-label={`Remove ${item.title}`}
              onClick={() => remove({ item })}
            >
              ×
            </button>
          </div>
        ))}
        <div style="display:flex;gap:9px;padding-top:8px">
          <button type="button" onClick={() => add({})}>+ Label</button>
          <button
            type="button"
            aria-label="Add second label"
            onClick={() => add({})}
          >
            + Label
          </button>
          <button
            type="button"
            aria-label="Add third label"
            onClick={() => add({})}
          >
            + Label
          </button>
        </div>
      </section>
    ),
  };
});

export default ProjectList;
