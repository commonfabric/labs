// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Card {
  title: string;
}

export const Mount = pattern((
  s: PatternState<{ card: InstanceRef<Card> }>,
) => ({ [UI]: <article>{s.card}</article> }));
