/** Calls out at each table once a bakery in another space has closed. */

import {
  type Default,
  handler,
  type InstanceRef,
  once,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

type Bakery = InstanceRef<{ sign: string }>;

interface State {
  tables: Default<{ name: string; bakery: Bakery }[], []>;
  calls: Default<{ text: string }[], []>;
}

const lay = handler<{ bakery: Bakery; tables: string[] }, State>(
  ({ bakery, tables }, s) => {
    for (const name of tables) s.tables.push({ name, bakery });
  },
);

const hear = handler<{ text: string }, State>(({ text }, s) => {
  s.calls.push({ text });
});

export default pattern((s: PatternState<State>) => {
  const send = hear(s);
  return {
    tables: s.tables.map((row) => ({ name: row.name, sign: row.bakery.sign })),
    callCount: s.calls.length,
    heard: s.calls.map((row) => row.text),
    unsent: s.tables.map((row) =>
      once(
        send,
        row.bakery.sign === "Closed"
          ? { text: `Closed, says table ${row.name}.` }
          : undefined,
      ).pending
    ),
    send,
    lay: lay(s),
    [TITLE]: "Listener",
    [UI]: (
      <section>
        <ul>
          {s.tables.map((row) => <li>{row.name}: {row.bakery.sign}</li>)}
        </ul>
        <p>{s.calls.length} calls</p>
      </section>
    ),
  };
});
