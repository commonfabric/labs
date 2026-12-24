/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
/** A plain list whose view does some work for each saved row. */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";
interface Row {
  words: string;
}
type State = { rows: PerSpace<Default<Row[], []>> };
const add = handler<{ count: number }, State>(({ count }, s) => {
  for (let i = 0; i < count; i++) {
    s.rows.push({
      words: "the quick brown fox jumps over the lazy dog and goes home",
    });
  }
});
const clear = handler<void, State>((_, s) => {
  for (const r of s.rows) s.rows.remove(r);
});
export default pattern((s: PatternState<State>) => ({
  add: add(s),
  clear: clear(s),
  count: s.rows.length,
  [UI]: (
    <div>
      <p>The page is here. {s.rows.length} rows.</p>
      <button type="button" onClick={clear(s)}>Clear</button>
      <p>
        {s.rows.map((r) =>
          r.words.split(" ").map((w) => w.slice(0, 1)).join("")
        ).join(" ").length} letters
      </p>
    </div>
  ),
}));
