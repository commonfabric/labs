/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

type State = {
  x: PerSession<Default<number, 0>>;
  y: PerSession<Default<number, 0>>;
};
const put = handler<{ x: number; y: number }, State>((e, s) => {
  s.x = e.x;
  s.y = e.y;
});
export default pattern((s: PatternState<State>) => ({
  [TITLE]: "Press position",
  [UI]: (
    <main>
      <p>{s.x} {s.y}</p>
      <div
        style="position:relative;width:100%;aspect-ratio:2;background-color:#eeddcc"
        onPointerDown={(e: { clientX: number; clientY: number }) =>
          put(s)({ x: e.clientX, y: e.clientY })}
      />
    </main>
  ),
}));
