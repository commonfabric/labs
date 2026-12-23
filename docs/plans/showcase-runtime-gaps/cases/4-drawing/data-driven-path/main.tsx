/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

/** A track whose end follows a stored number. */
export default pattern((
  s: PatternState<{ x: PerSpace<Default<number, 80>> }>,
) => ({
  [UI]: (
    <svg viewBox="0 0 200 100" width="200" height="100">
      <path
        d={`M0 20 H40 L${s.x} 60 H200`}
        fill="none"
        stroke="#ee6a12"
        stroke-width="10"
      />
    </svg>
  ),
}));
