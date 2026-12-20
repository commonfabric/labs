// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Finds an entry whose item is the row sent in the event. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Item {
  name: string;
}

interface Entry {
  item: Item;
  note: string;
}

type State = {
  items: Default<Item[], []>;
  entries: Default<Entry[], []>;
  found: Default<string, "">;
};

const record = handler<{ item: Item; note: string }, State>(
  ({ item, note }, s) => {
    s.entries.push({ item, note });
  },
);

const match = handler<{ item: Item }, State>(({ item }, s) => {
  const entry = s.entries.find((row) => row.item === item);
  s.found = entry === undefined ? "missing" : entry.note;
});

export default pattern((s: PatternState<State>) => {
  const save = record(s);
  const check = match(s);
  return {
    found: s.found,
    [UI]: (
      <section>
        {s.items.map((item) => (
          <div>
            <button
              type="button"
              onClick={() => save({ item, note: "first note" })}
            >
              {`First ${s.items.indexOf(item)}`}
            </button>
            <button
              type="button"
              onClick={() => save({ item, note: "second note" })}
            >
              {`Second ${s.items.indexOf(item)}`}
            </button>
            <button
              type="button"
              onClick={() => check({ item })}
            >
              {`Match ${item.name} ${s.items.indexOf(item)}`}
            </button>
          </div>
        ))}
      </section>
    ),
  };
});
