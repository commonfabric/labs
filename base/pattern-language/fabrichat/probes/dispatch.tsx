// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  type Verb,
} from "@commonfabric/pattern-language";

interface Card {
  open: Verb<{ expanded: boolean }>;
}

interface Row {
  card: InstanceRef<Card>;
}

const open = handler<void, Row>((_, s) => {
  s.card.open({ expanded: true });
});

export const Dispatch = pattern((s: PatternState<Row>) => ({ open: open(s) }));
