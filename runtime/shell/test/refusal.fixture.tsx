// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type RequiresOwner,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  sold: Default<number, 0>;
  other?: InstanceRef<{ sold: number }>;
}

/** The server decides each sale, because only an owner may make one. */
const sell = handler<RequiresOwner<{ loaves: number }>, State>(
  ({ loaves }, s) => {
    if (loaves > 1) throw new Error("Only one loaf is left.");
    s.sold += loaves;
  },
);

/** A page taller than the window, with its buttons at the end. */
export default pattern((s: PatternState<State>) => {
  const buy = sell(s);
  return {
    sold: s.sold,
    [UI]: (
      <div>
        <section>
          <div style="height: 3000px">Menu</div>
          <button type="button" onClick={() => buy({ loaves: 2 })}>
            Buy two
          </button>
          <button type="button" onClick={() => buy({ loaves: 1 })}>
            Buy one
          </button>
          <p>Sold {s.sold}</p>
        </section>
        {s.other !== undefined && <div>{s.other}</div>}
      </div>
    ),
  };
});
