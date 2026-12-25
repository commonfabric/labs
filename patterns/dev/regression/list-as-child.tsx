// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Shows lists, and conditions with two kinds of values, inside elements. */

import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  tags: Default<string[], []>;
  rows: Default<{ name: string; nick?: string }[], []>;
  open: Default<boolean, false>;
  title: Default<string, "">;
  note?: string;
};

function mixed(title: string, tags: number): (string | number)[] {
  return title === "" ? [] : [title, tags];
}

export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <main>
      <h1>{s.tags}</h1>
      <h2>{mixed(s.title, s.tags.length)}</h2>
      <h3>{s.rows.map((row) => `${row.name};`)}</h3>
      <h4>{s.tags.map((tag) => [tag, "!"])}</h4>
      <h5>
        {s.open && s.title}
        {s.open ? s.tags : <b>closed</b>}
      </h5>
      <h6>
        {s.title || <b>no title</b>}
        {s.note ?? <i>no note</i>}
        {s.open ? s.rows.map((row) => <b>{row.name}</b>) : null}
      </h6>
      <p>
        {s.open && s.title && <b>{s.title.length}</b>}
        {s.tags.length || "no tags"}
        {s.rows.map((row) => row.name === "Ben" ? <b>Ben!</b> : row.name)}
      </p>
      <ol>
        {s.rows.map((row) => row.nick)}
        {s.rows.map((row) => [row.nick === undefined ? null : row.nick, "."])}
      </ol>
    </main>
  ),
}));
