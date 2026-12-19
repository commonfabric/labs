// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

export const Layout = pattern((s: PatternState<{ title: string }>) => ({
  [UI]: <div style="display:grid;grid-template-columns:1fr 2fr">{s.title}</div>,
}));
