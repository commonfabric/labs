/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */
import {
  type Default,
  pattern,
  type PatternState,
  type PerSpace,
  UI,
} from "@commonfabric/pattern-language";

/** A station name at 45 degrees, as on most transit maps. */
export default pattern((
  s: PatternState<{ name: PerSpace<Default<string, "Albarracín">> }>,
) => ({
  [UI]: (
    <p style="transform:rotate(-45deg);transform-origin:left bottom">
      {s.name}
    </p>
  ),
}));
