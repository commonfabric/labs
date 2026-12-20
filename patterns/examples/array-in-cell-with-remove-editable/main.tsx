/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Edits one row at a time while preserving the identity of equal-looking items. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

interface Item {
  text: Default<string, "">;
}

type Input = {
  title: Default<string, "untitled">;
  items: Default<Item[], []>;
  draft: PerSession<Default<string, "">>;
  // Positions start at one. A removal invalidates pending edits in every session.
  selected: PerSession<Default<number, 0>>;
  selectedRevision: PerSession<Default<number, 0>>;
  revision: Default<number, 0>;
};

// deno-lint-ignore ban-types -- Submit reads the current draft.
type Click = {};

const addItem = handler<{ detail: { message: string } }, Input>((e, s) => {
  s.items.push({ text: e.detail.message });
});

const draft = handler<{ value: string }, Input>((e, s) => {
  s.draft = e.value;
});

const send = handler<Click, Input>((_, s) => {
  s.items.push({ text: s.draft });
  s.draft = "";
});

const select = handler<{ item: Item }, Input>(({ item }, s) => {
  if (s.items.includes(item)) {
    s.selected = s.items.indexOf(item) + 1;
    s.selectedRevision = s.revision;
  }
});

const updateItem = handler<{ value: string }, Input>(({ value }, s) => {
  if (s.selected === 0 || s.selectedRevision !== s.revision) {
    throw new Error("Select an item to edit.");
  }
  const target = s.items.at(s.selected - 1);
  if (target === undefined) throw new Error("Item unavailable.");
  target.text = value;
  s.selected = 0;
});

const removeItem = handler<{ item: Item }, Input>(({ item }, s) => {
  if (s.items.includes(item)) {
    s.items.remove(item);
    s.revision += 1;
  }
});

/** Appends through Send or addItem, and edits the selected row on change. */
export const EditableList = pattern((s: PatternState<Input>) => {
  const active = s.selectedRevision === s.revision && s.selected > 0
    ? s.items.at(s.selected - 1)
    : undefined;
  const choose = select(s);
  const remove = removeItem(s);
  const edit = updateItem(s);
  return {
    name: s.title,
    title: s.title,
    items: s.items.map((item) => ({ text: item.text })),
    addItem: addItem(s),
    updateItem: edit,
    [UI]: (
      <section style="display:grid;gap:1rem;max-width:38rem;padding:1rem">
        <h3 role="heading">{s.title}</h3>
        <p>Editable Array with Remove</p>
        {s.items.map((item) => (
          <div style="display:flex;gap:0.5rem">
            <button
              type="button"
              aria-label={`Edit ${s.items.indexOf(item) + 1}: ${item.text}`}
              onClick={() => choose({ item })}
            >
              Edit
            </button>
            <input
              aria-label={`Item ${s.items.indexOf(item) + 1}: ${item.text}`}
              value={item.text}
              disabled={item !== active}
              onChange={item === active ? edit : undefined}
            />
            <button
              type="button"
              aria-label={`Remove ${s.items.indexOf(item) + 1}: ${item.text}`}
              onClick={() => remove({ item })}
            >
              Remove
            </button>
          </div>
        ))}
        <input
          placeholder="Type a message..."
          aria-label="Message"
          value={s.draft}
          onChange={draft(s)}
        />
        <button type="button" onClick={send(s)}>Send</button>
      </section>
    ),
  };
});

export default EditableList;
