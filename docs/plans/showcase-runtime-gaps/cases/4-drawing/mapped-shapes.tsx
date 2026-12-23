/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Stitch {
  yarn: string;
}

interface State {
  color: Default<string, "#27476b">;
  row: Default<Stitch[], [{ yarn: "#27476b" }, { yarn: "#f4f0e6" }]>;
}

export default pattern((s: PatternState<State>) => ({
  ok: s.row.length === 2,
  [UI]: (
    <svg viewBox="0 0 20 10">
      {s.row.map((stitch) => <path d="M0 0h10v10h-10z" fill={stitch.yarn} />)}
    </svg>
  ),
}));
