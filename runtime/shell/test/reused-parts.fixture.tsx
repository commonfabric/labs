// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

interface Entry {
  name: string;
  place: number;
  count: Default<number, 0>;
  open: Default<boolean, true>;
}
interface Named {
  name: string;
}
interface Board {
  entries: Default<Entry[], []>;
  presses: Default<number, 0>;
}

const fill = handler<void, Board>((_, s) => {
  for (let place = 1; place <= 12; place++) {
    s.entries.push({ name: `Card ${place}`, place });
  }
  s.presses += 1;
});
const count = handler<Named, Board>(({ name }, s) => {
  for (const entry of s.entries) if (entry.name === name) entry.count += 1;
  s.presses += 1;
});
const turn = handler<Named, Board>(({ name }, s) => {
  for (const entry of s.entries) {
    if (entry.name === name) entry.open = !entry.open;
  }
  s.presses += 1;
});
const reverse = handler<void, Board>((_, s) => {
  for (const entry of s.entries) entry.place = -entry.place;
  s.presses += 1;
});

/** One part of the page for each entry. */
export const Card = pattern((
  s: PatternState<{ name: string; count: number; add: Verb<Named> }>,
) => ({
  [UI]: (
    <div>
      <button type="button" onClick={() => s.add({ name: s.name })}>
        Count {s.name}
      </button>
      <b>{s.name} has {s.count}</b>
    </div>
  ),
}));

export default pattern((s: PatternState<Board>) => ({
  [UI]: (
    <section>
      <button type="button" onClick={fill(s)}>Fill</button>
      <button type="button" onClick={reverse(s)}>Reverse</button>
      <i>{s.presses} presses</i>
      {s.entries.toSorted((a, b) => a.place - b.place).map((entry) => (
        <article>
          <button
            type="button"
            onClick={() => turn(s)({ name: entry.name })}
          >
            Turn {entry.name}
          </button>
          {entry.open
            ? <Card name={entry.name} count={entry.count} add={count(s)} />
            : <em>Closed</em>}
        </article>
      ))}
    </section>
  ),
}));
