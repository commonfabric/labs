// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type InstanceRef,
  pattern,
  type PatternState,
  type RequiresIntegrity,
  UI,
} from "@commonfabric/pattern-language";
type Reviewed = readonly [
  {
    type: "https://commonfabric.org/cfc/atom/PolicyCertified";
    policy: "chat-card";
  },
];
interface Card {
  title: RequiresIntegrity<string, Reviewed>;
}

export const Byline = pattern((
  s: PatternState<{ card: InstanceRef<Card> }>,
) => ({ [UI]: <p>{s.card.title}</p> }));
