// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type Available,
  isReady,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";
/** Shows a withheld profile without aliasing its value to an empty name. */
export const Badge = pattern((
  s: PatternState<{ name: Available<string> }>,
) => ({
  [UI]: <span>{isReady(s.name) ? s.name : "Profile unavailable"}</span>,
}));
