import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Line {
  text: string;
}
type State = {
  broken: Default<boolean, false>;
  count: Default<number, 0>;
  lines: Default<Line[], [{ text: "The part works" }]>;
};

const add = handler<void, State>((_, s) => {
  s.count += 1;
});

const setBroken = handler<{ to: boolean }, State>(({ to }, s) => {
  s.broken = to;
});

function shown(text: string, broken: boolean) {
  if (broken) throw new Error("The part is broken.");
  return text !== "";
}

/** A sub-pattern whose view fails while `broken` is set. */
export const Part = pattern((
  s: PatternState<{ lines: Line[]; broken: boolean }>,
) => ({
  [UI]: (
    <div>
      {s.lines.filter((line) => shown(line.text, s.broken)).map((line) => (
        <p>{line.text}</p>
      ))}
    </div>
  ),
}));

/** A page of its own, because some releases refuse a page with such a part. */
export default pattern((s: PatternState<State>) => ({
  count: s.count,
  setBroken: setBroken(s),
  [UI]: (
    <main>
      <p>Count: {s.count}</p>
      <button type="button" onClick={add(s)}>Count</button>
      <section>
        <Part lines={s.lines} broken={s.broken} />
      </section>
    </main>
  ),
}));
