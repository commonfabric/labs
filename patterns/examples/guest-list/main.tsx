/** Shares counters across tabs and keeps each tab's selection local. */

import {
  type Default,
  guest,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import type { Item, ListContract } from "./contract.ts";

/** Persistent list with a separate selection in each tab. */
interface State {
  /** Counters visible to everyone in the space. */
  items: PerSpace<Default<Item[], []>>;

  /** Row chosen in this tab. */
  selected: PerSession<Item | undefined>;
}

const ItemPad = guest<ListContract>({
  document: "./index.html",
  script: "./guest.js",
});

const add = handler<{ label: string }, State>(({ label }, s) => {
  s.items.push({ label, count: 0 });
});

const bump = handler<{ item: Item }, State>(({ item }, s) => {
  const row = s.items.find((r) => r === item);
  if (row !== undefined) row.count = row.count + 1;
});

const select = handler<{ item: Item }, State>(({ item }, s) => {
  if (s.items.includes(item)) s.selected = item;
});

const remove = handler<{ item: Item }, State>(({ item }, s) => {
  if (s.selected === item) s.selected = undefined;
  s.items.remove(item);
});

/** Looks up the selection so a removal in another tab hides its controls. */
export default pattern((s: PatternState<State>) => {
  const selected = s.items.find((row) => row === s.selected);
  const append = add(s);
  const discard = remove(s);
  return {
    items: s.items,
    selected,
    add: append,
    bump: bump(s),
    select: select(s),
    remove: discard,
    [TITLE]: "Guest list",
    [UI]: (
      <cf-theme>
        <button type="button" onClick={() => append({ label: "Plum" })}>
          Add plum
        </button>
        <button type="button" onClick={() => append({ label: "Pear" })}>
          Add pear
        </button>
        {selected !== undefined && (
          <button
            type="button"
            onClick={() => discard({ item: selected })}
          >
            Remove {selected.label} ({selected.count})
          </button>
        )}
        <ItemPad items={s.items} onBump={bump(s)} onSelect={select(s)} />
      </cf-theme>
    ),
  };
});
