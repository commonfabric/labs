/** Asks a service from the page and shows its answer. */

import {
  type Default,
  fetchText,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  path: Default<string, "/answered">;
  clicks: Default<number, 0>;
}

const press = handler<void, State>((_, s) => {
  s.clicks += 1;
});

export default pattern((s: PatternState<State>) => {
  const page = fetchText({ url: s.path });
  return {
    clicks: s.clicks,
    press: press(s),
    pending: page.pending,
    result: page.result ?? "",
    error: page.error ?? "",
    [TITLE]: "Request",
    [UI]: (
      <section>
        <button type="button" onClick={press(s)}>
          Pressed {s.clicks} times
        </button>
        <p>{page.pending ? "waiting" : "done"}</p>
        <p>{page.result ?? ""}</p>
        <p>{page.error ?? ""}</p>
      </section>
    ),
  };
});
