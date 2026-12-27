import {
  type Default,
  fetchText,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  path: Default<string, "/api/example">;
  clicks: Default<number, 0>;
};

const press = handler<void, State>((_, s) => {
  s.clicks += 1;
});

export default pattern((s: PatternState<State>) => {
  const page = fetchText({ url: s.path });
  return {
    [UI]: (
      <section>
        <p>{s.path}</p>
        <button type="button" onClick={press(s)}>
          Pressed {s.clicks} times
        </button>
        <p>{page.pending ? "waiting" : "done"}</p>
        <p>{page.error ?? "no error"}</p>
      </section>
    ),
  };
});
