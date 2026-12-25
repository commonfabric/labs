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
  lines: Default<Line[], [{ text: "The card works" }]>;
};

const setBroken = handler<{ to: boolean }, State>(({ to }, s) => {
  s.broken = to;
});

function shown(text: string, broken: boolean) {
  if (broken) throw new Error("The card is broken.");
  return text !== "";
}

/** An instance whose view fails while `broken` is set. */
export default pattern((s: PatternState<State>) => ({
  broken: s.broken,
  setBroken: setBroken(s),
  [UI]: (
    <div>
      {s.lines.filter((line) => shown(line.text, s.broken)).map((line) => (
        <p>{line.text}</p>
      ))}
    </div>
  ),
}));
