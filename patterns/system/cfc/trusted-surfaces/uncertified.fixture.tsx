// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Tests use this page to give a publication values that nobody confirmed. */

import {
  type Default,
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

import { TrustedPublishSurface } from "./publish.tsx";

/** What the page shows of a publication. */
type Publication = { savedTitle: string; reviewedTitle: string };

type State = {
  publications: Default<{ piece: InstanceRef<Publication> }[], []>;
};

/** No press saved this title. */
const forgeSaved = handler<void, State>((_, s) => {
  const piece: InstanceRef<Publication> = TrustedPublishSurface({
    savedTitle: "Unsigned title",
  });
  s.publications.push({ piece });
});

/** No press reviewed this title. */
const forgeReviewed = handler<void, State>((_, s) => {
  const piece: InstanceRef<Publication> = TrustedPublishSurface({
    reviewedTitle: "Unreviewed title",
  });
  s.publications.push({ piece });
});

/** An ordinary creation, which starts with the defaults. */
const start = handler<void, State>((_, s) => {
  const piece: InstanceRef<Publication> = TrustedPublishSurface({});
  s.publications.push({ piece });
});

export default pattern((s: PatternState<State>) => ({
  forgeSaved: forgeSaved(s),
  forgeReviewed: forgeReviewed(s),
  start: start(s),
  saved: s.publications.map((p) => p.piece.savedTitle),
  reviewed: s.publications.map((p) => p.piece.reviewedTitle),
}));
