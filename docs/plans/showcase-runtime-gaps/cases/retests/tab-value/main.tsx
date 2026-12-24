/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

interface Row {
  name: string;
  why?: string;
}
interface State {
  rows: PerSpace<Default<Row[], []>>;
  chosen?: PerSession<Row>;
}

export const add = handler<void, Pick<State, "rows">>((_, s) => {
  s.rows.push({ name: "spring", why: "" });
});
export const choose = handler<{ row: Row }, Pick<State, "chosen">>(
  ({ row }, s) => {
    s.chosen = row;
  },
);
/** The same, after a look at the shared rows. */
export const chooseListed = handler<
  { row: Row },
  Pick<State, "rows" | "chosen">
>(({ row }, s) => {
  if (s.rows.includes(row)) s.chosen = row;
});
/** Writes whether the handler finds the chosen row. */
export const write = handler<
  { value: string },
  Pick<State, "rows" | "chosen">
>(({ value }, s) => {
  const row = s.chosen;
  if (row === undefined) {
    s.rows.push({ name: `no chosen row for ${value}` });
  } else {
    row.why = value;
  }
});

export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <div>
      <button type="button" onClick={add(s)}>Add</button>
      {s.rows.map((row) => (
        <div>
          <p>{row.name}: [{row.why}]</p>
          <button type="button" onClick={() => choose(s)({ row })}>
            Choose
          </button>
          <button type="button" onClick={() => chooseListed(s)({ row })}>
            Choose listed
          </button>
          {s.chosen === row && (
            <input aria-label="why" value={row.why} onChange={write(s)} />
          )}
        </div>
      ))}
    </div>
  ),
}));
