import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

interface Line {
  text: string;
}
type State = {
  written: Default<number, 0>;
  stored: Default<string, "">;
  lines: PerSession<Default<Line[], []>>;
};

/** The tab alone knows what this does. */
const write = handler<void, State>((_, s) => {
  s.lines.push({ text: "own" });
});

/** What this adds to the tab depends on a stored value. */
const writeCounted = handler<void, State>((_, s) => {
  s.written += 1;
  s.lines.push({ text: `line ${s.written}` });
});

const store = handler<void, State>((_, s) => {
  let all = "";
  for (const line of s.lines) all = `${all}/${line.text}`;
  s.stored = all;
});

/** A page whose handlers change and read a list of the tab. */
export default pattern((s: PatternState<State>) => ({
  written: s.written,
  [UI]: (
    <main>
      <p>Written: {s.written}</p>
      <p>Stored: {s.stored}</p>
      <button type="button" onClick={write(s)}>Write a line</button>
      <button type="button" onClick={writeCounted(s)}>
        Write a counted line
      </button>
      <button type="button" onClick={store(s)}>Store the lines</button>
    </main>
  ),
}));
