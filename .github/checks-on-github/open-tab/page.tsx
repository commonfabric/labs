import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type PerSession,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

interface Item {
  title: string;
}
type Counter = InstanceRef<{ total: number; add: Verb<{ by: number }> }>;
type State = {
  counter: Counter;
  items: Default<Item[], []>;
  made: Default<number, 0>;
  presses: PerSession<Default<number, 0>>;
};

/** Changes only the value of this tab. */
const pressHere = handler<void, State>((_, s) => {
  s.presses += 1;
});

const addRow = handler<void, State>((_, s) => {
  s.made += 1;
  s.items.push({ title: `row ${s.made}` });
});

const removeRow = handler<{ title: string }, State>(({ title }, s) => {
  const row = s.items.find((item) => item.title === title);
  if (row === undefined) throw new Error("There is no such row.");
  s.items.remove(row);
});

/** The part that draws one row. */
export const Row = pattern((
  s: PatternState<{ title: string; remove: Verb<{ title: string }> }>,
) => ({
  [UI]: (
    <li>
      <span>Drawn {s.title}</span>
      <button type="button" onClick={() => s.remove({ title: s.title })}>
        Remove {s.title}
      </button>
    </li>
  ),
}));

export default pattern((s: PatternState<State>) => ({
  titles: s.items.map((item) => ({ title: item.title })),
  count: s.items.length,
  [UI]: (
    <main>
      <p>In this tab: {s.presses}</p>
      <button type="button" onClick={pressHere(s)}>Press here</button>
      <p>Other instance: {s.counter.total}</p>
      <button type="button" onClick={() => s.counter.add({ by: 1 })}>
        Add to the other instance
      </button>
      <p>Rows: {s.items.length}</p>
      <button type="button" onClick={addRow(s)}>Add a row</button>
      <ul>
        {s.items.map((item) => (
          <Row
            title={item.title}
            remove={removeRow(s)}
          />
        ))}
      </ul>
    </main>
  ),
}));
