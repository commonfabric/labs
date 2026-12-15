// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Filters pending items and records which visible row was activated. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

// deno-lint-ignore ban-types -- Clicks carry no data.
type Click = {};

interface Item {
  name: string;
  status: "pending" | "done";
}

type State = {
  items: Default<Item[], []>;
  filter: PerSession<Default<"pending" | "done" | "all", "all">>;
  counter: Default<number, 1>;
  lastLog: PerSession<Default<string, "">>;
};

const add = handler<Click, State>((_, s) => {
  s.items.push({ name: `Item ${s.counter}`, status: "pending" });
  s.counter += 1;
});

const change = handler<{ value: string }, State>(({ value }, s) => {
  if (value === "done") s.filter = "done";
  else if (value === "pending") s.filter = "pending";
  else if (value === "all") s.filter = "all";
});

const log = handler<{ item: Item }, State>(({ item }, s) => {
  if (
    s.items.includes(item) &&
    (s.filter === "all" ||
      (s.filter === "pending" && item.status === "pending") ||
      (s.filter === "done" && item.status === "done"))
  ) s.lastLog = item.name;
});

export default pattern((s: PatternState<State>) => {
  const select = change(s);
  const record = log(s);
  const shown = s.items.filter((item) =>
    s.filter === "all" ||
    (s.filter === "pending" && item.status === "pending") ||
    (s.filter === "done" && item.status === "done")
  );
  return {
    name: "Computed Array Bug",
    items: s.items.map((item) => ({ name: item.name, status: item.status })),
    count: shown.length,
    lastLog: s.lastLog,
    [UI]: (
      <section style="padding:1rem">
        <header role="tablist">
          <button
            role="tab"
            type="button"
            disabled={s.filter === "all"}
            onClick={() => select({ value: "all" })}
          >
            All
          </button>
          <button
            role="tab"
            type="button"
            disabled={s.filter === "pending"}
            onClick={() => select({ value: "pending" })}
          >
            Pending
          </button>
          <button
            role="tab"
            type="button"
            disabled={s.filter === "done"}
            onClick={() => select({ value: "done" })}
          >
            Done
          </button>
        </header>
        <button type="button" onClick={add(s)}>Add Pending Item</button>
        <p role="status">{`Filter: ${s.filter} | Total: ${s.items.length}`}</p>
        {shown.map((item) => (
          <div style="padding:0.5rem;background-color:#eee;border-radius:4px">
            <span role="note">{item.name}</span>
            <button
              type="button"
              aria-label={`log ${item.name}`}
              onClick={() => record({ item })}
            >
              log
            </button>
          </div>
        ))}
      </section>
    ),
  };
});
