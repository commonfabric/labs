// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Default values in the parameters of handlers, helpers and row callbacks, and
 * records that leave out an optional field.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface Item {
  title: string;
  size?: number;
}

interface State {
  items: Default<Item[], []>;
  tens: Default<number, 0>;
  tickets: Default<string, "">;
}

function name(title: string, size = 10, unit?: string): string {
  return `${title} ${size}${unit ?? ""}`;
}

interface Added {
  title: string;
  size?: number;
  times?: number;
}

const add = handler<Added, State>(({ title, size, times = 1 }, s) => {
  for (let i = 0; i < times; i++) s.items.push({ title, size });
});

const count = handler<void, State>((_, s) => {
  s.tens = s.items.filter(({ size = 10 }) => size === 10).length;
});

function next(s: PatternState<State>): number {
  s.tens += 1;
  return s.tens;
}

/** The default changes the state in each call that needs it. */
function ticket(s: PatternState<State>, id = next(s)): string {
  return `#${id}`;
}

/** Changes the list of the record that it gets. */
function grow(box: { sizes: number[]; note?: string }): string {
  box.sizes.push(2);
  return `${box.sizes.length}${box.note ?? ""}`;
}

const issue = handler<void, State>((_, s) => {
  const own = [1, 2, 3].map(() => `${ticket(s)}/${s.tens}`);
  const sizes = [1];
  const box = { sizes };
  s.tickets = `${own.join(" ")} ${ticket(s, 0)} ${grow(box)}/${sizes.length}`;
});

type Named = { title: string; size?: number };

function fields({ title, size }: Named): string {
  return `${title} ${size === undefined ? "none" : size}`;
}

function early(item: Named, now: boolean) {
  if (now) return { title: "early" };
  return item;
}

/** Reads both fields of records that are written without a size. */
function completed(): string[] {
  const full: Named = { title: "full", size: 4 };
  const bare = { title: "bare" };
  const list = [{ title: "listed" }, full];
  const absent = list.find(({ title }) => title === "absent");
  const many = list.length > 1;
  return [
    fields(bare),
    fields(many ? { title: "chosen" } : full),
    fields(many ? full : { title: "chosen" }),
    fields(many ? bare : full),
    fields(absent ?? { title: "other" }),
    fields(absent ?? bare),
    list.map(fields).join(", "),
    fields(early(full, many)),
    fields(early(full, !many)),
  ];
}

/** A size that is left out counts as ten everywhere. */
export default pattern((s: PatternState<State>) => ({
  [TITLE]: "Sizes",
  names: s.items.map(({ title, size }) => name(title, size)).join(", "),
  units: s.items.map(({ title }) => name(title, undefined, "kg")).join(", "),
  lines: s.items.map(({ title, size = 10 }) => `${title}: ${size}`),
  shown: s.items.filter(({ size = 10 }) => size === 10).length,
  tens: s.tens,
  tickets: s.tickets,
  completed: completed(),
  add: add(s),
  count: count(s),
  issue: issue(s),
  [UI]: (
    <ul>
      {s.items.map(({ title, size = 10 }) => <li>{title}: {size}</li>)}
    </ul>
  ),
}));
