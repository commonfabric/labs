// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  start: Default<number, 0>;
  notes: Default<{ title: string; at: number }[], []>;
};

const start = handler<void, State>((_, s, ctx) => {
  s.start = ctx.time * 1000;
  s.notes.push({ title: "Marker", at: s.start - 1000 });
});

const add = handler<void, State>((_, s) => {
  s.notes.push({ title: "Note", at: Date.now() });
});

const early = handler<void, State>((_, s) => {
  const at = Date.now();
  if (at >= s.start) throw new Error("Too late");
  s.notes.push({ title: "Early", at });
});

export default pattern((s: PatternState<State>) => ({
  [UI]: (
    <main>
      <button type="button" onClick={start(s)}>Start</button>
      <button type="button" onClick={add(s)}>Add</button>
      <button type="button" onClick={early(s)}>Early entry</button>
      <output>{s.start}</output>
      {s.notes.toSorted((a, b) => a.at - b.at).map((note) => (
        <p>{note.title} {note.at}</p>
      ))}
    </main>
  ),
}));
