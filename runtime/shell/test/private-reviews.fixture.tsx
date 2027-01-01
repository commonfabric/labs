/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

import {
  type AllowListingSkip,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  listWithSkip,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

type Own = readonly [{
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
}];

type State = {
  reviews: AllowListingSkip<Confidential<Default<{ text: string }[], []>, Own>>;
};

const add = handler<{ text: Confidential<string, Own> }, State>(
  ({ text }, s) => {
    s.reviews.push({ text });
  },
);

const check = handler<void, State>((_, s) => {
  if (s.reviews.length === 0) throw new Error("Empty list");
});

export default pattern((s: PatternState<State>) => {
  const send = add(s);
  return {
    [UI]: (
      <main>
        <button type="button" onClick={() => send({ text: "Hidden comment" })}>
          Write
        </button>
        <button type="button" onClick={check(s)}>Check</button>
        {listWithSkip(s.reviews).map((review) => <p>{review.text}</p>)}
      </main>
    ),
  };
});
