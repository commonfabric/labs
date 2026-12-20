/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Shares the list with its parent and keeps unfinished input in the session. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** A row keeps its identity through changes to all three fields. */
export interface CheckItem {
  title: string;
  done: Default<boolean, false>;
  quantity: Default<number, 1>;
}

type Settings = {
  selection: PerSession<CheckItem | undefined>;
  placeholder: Default<string, "Add an item…">;
  emptyMessage: Default<string, "Nothing here yet.">;
  showQuantity: Default<boolean, false>;
  draft: PerSession<Default<string, "">>;
};

/** A standalone list starts empty unless the caller seeds it. */
export type CheckListInput = Settings & { items: Default<CheckItem[], []> };

/** A host supplies the collection that the handlers edit. */
export type BoundInput = Settings & { items: CheckItem[] };

const add = handler<{ title: string; quantity?: number }, BoundInput>(
  (e, s) => {
    const title = e.title.trim();
    if (title !== "") {
      s.items.push({ title, done: false, quantity: e.quantity ?? 1 });
    }
  },
);

const toggle = handler<{ item: CheckItem }, BoundInput>(({ item }, s) => {
  if (s.items.includes(item)) item.done = !item.done;
});

const remove = handler<{ item: CheckItem }, BoundInput>(({ item }, s) => {
  if (s.items.includes(item)) s.items.remove(item);
});

const clear = handler<void, BoundInput>((_, s) => {
  for (const item of s.items.filter((item) => item.done)) s.items.remove(item);
});

const edit = handler<{ item: CheckItem }, BoundInput>(({ item }, s) => {
  if (s.items.includes(item)) s.selection = item;
});

const rename = handler<{ value: string }, BoundInput>(({ value }, s) => {
  const item = s.selection;
  if (item !== undefined && s.items.includes(item)) item.title = value;
});

const changeQuantity = handler<{ value: string }, BoundInput>(
  ({ value }, s) => {
    if (!s.showQuantity) return;
    const item = s.selection;
    if (item !== undefined && s.items.includes(item)) {
      item.quantity = Number(value);
    }
  },
);

const draft = handler<{ value: string }, BoundInput>((e, s) => {
  s.draft = e.value;
});

const submit = handler<void, BoundInput>((_, s) => {
  const title = s.draft.trim();
  if (title !== "") s.items.push({ title, done: false, quantity: 1 });
  s.draft = "";
});

/** Projects the same rows for the public verbs and the inline editor. */
export function checklistView(s: PatternState<CheckListInput>) {
  const remainingCount = s.items.filter((item) => !item.done).length;
  const completedCount = s.items.filter((item) => item.done).length;
  const toggleItem = toggle(s);
  const removeItem = remove(s);
  const clearCompleted = clear(s);
  const choose = edit(s);
  const updateTitle = rename(s);
  const updateQuantity = changeQuantity(s);
  // Event payloads supply the new value. Keep the target by reference
  // so a concurrent removal cannot shift an edit to a neighboring row.
  const active = s.selection;
  const summary = s.items.map((item) =>
    `${item.done ? "done" : "open"}: ${item.title}`
  ).join(", ");
  return {
    name: `Checklist (${remainingCount} left)`,
    items: s.items,
    editing: s.items.filter((item) => item === active),
    remainingCount,
    completedCount,
    summary,
    titles: s.items.map((item) => item.title),
    quantities: s.items.map((item) => item.quantity),
    completed: s.items.map((item) => item.done),
    addItem: add(s),
    toggleItem,
    removeItem,
    clearCompleted,
    [UI]: (
      <section style="display:grid;gap:0.75rem;padding:0.75rem">
        <p role="status">{`${remainingCount} left, ${completedCount} done`}</p>
        {completedCount > 0 && (
          <button type="button" onClick={clearCompleted}>
            Clear completed
          </button>
        )}
        {s.items.map((item) => (
          <div style="display:flex;align-items:center;gap:0.5rem">
            <cf-checkbox
              role="checkbox"
              aria-label={`Toggle ${s.items.indexOf(item) + 1}: ${item.title}`}
              checked={item.done}
              onClick={() => toggleItem({ item })}
            />
            {s.showQuantity && (
              <input
                aria-label={`Quantity of ${item.title}`}
                type="number"
                style="width:4.5rem"
                value={`${item.quantity}`}
                disabled={item !== active}
                onChange={item === active ? updateQuantity : undefined}
              />
            )}
            <input
              aria-label={`Title of ${item.title}`}
              style="flex:1;min-width:0"
              value={item.title}
              disabled={item !== active}
              onChange={item === active ? updateTitle : undefined}
            />
            <button
              type="button"
              aria-label={`Edit ${s.items.indexOf(item) + 1}: ${item.title}`}
              onClick={() => choose({ item })}
            >
              Edit
            </button>
            <button
              type="button"
              aria-label={`Remove ${s.items.indexOf(item) + 1}: ${item.title}`}
              onClick={() => removeItem({ item })}
            >
              Remove
            </button>
          </div>
        ))}
        {s.items.length === 0 && <p>{s.emptyMessage}</p>}
        <input
          aria-label="New item"
          placeholder={s.placeholder}
          value={s.draft}
          onChange={draft(s)}
        />
        <button type="button" onClick={submit(s)}>Add</button>
      </section>
    ),
  };
}

/** Creates an independently stored checklist. */
export const CheckList = pattern(checklistView);

export default CheckList;
