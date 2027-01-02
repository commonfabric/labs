/** The rows of a grocery list, and the handlers that change them. */

import { type Default, handler } from "@commonfabric/pattern-language";

/**
 * One row of the list. It has no `id` field, because the runtime gives every
 * row an identity of its own. Two rows that both say "3 lemons" are still two
 * different rows.
 */
export interface Item {
  /** What to buy, with the amount if it matters. */
  name: string;

  /** Whether it is in the basket. */
  got: boolean;
}

export interface State {
  /** The rows, in the order in which they were added. A new list has these. */
  items: Default<Item[], [
    { name: "Oat milk"; got: false },
    { name: "Sourdough loaf"; got: false },
    { name: "6 eggs"; got: true },
    { name: "3 lemons"; got: false },
    { name: "Spinach"; got: false },
    { name: "Parmesan"; got: true },
  ]>;
}

/** `push` adds a row at the end. */
export const add = handler<{ name: string }, State>((event, s) => {
  const name = event.name.trim();
  if (name === "") throw new Error("Write what to buy.");
  s.items.push({ name, got: false });
});

/**
 * The event brings the row itself and not a copy of it, so a change to
 * `item.got` changes the list. If somebody has removed the row in the meantime,
 * the runtime refuses the event and nothing changes.
 *
 * The event also says what `got` becomes. If the handler turned the value around
 * instead, two people who tick the same row at once would undo each other.
 */
export const tick = handler<{ item: Item; got: boolean }, State>(
  ({ item, got }) => {
    item.got = got;
  },
);

/**
 * `remove` takes the row out, whatever its position is by now. The page has no
 * button for this in each row: the next row would move up under the pointer, and
 * the second press of a double click would remove it too.
 */
export const remove = handler<{ item: Item }, State>(({ item }, s) => {
  s.items.remove(item);
});

/** `filter` gives the rows that pass a test. The loop removes each of them. */
export const putAway = handler<void, State>((_, s) => {
  for (const item of s.items.filter((item) => item.got)) s.items.remove(item);
});
