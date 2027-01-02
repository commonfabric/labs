// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** Changes rows that their author and one other person may read. */

import {
  type AllowListingSkip,
  type AnyOf,
  type Confidential,
  type CurrentPrincipal,
  type Default,
  handler,
  listWithSkip,
  pattern,
  type PatternState,
  type Principal,
  UI,
  type UserRole,
} from "@commonfabric/pattern-language";

type Me = {
  type: "https://commonfabric.org/cfc/atom/User";
  subject: CurrentPrincipal;
};

interface Review {
  text: string;
}

interface State {
  baker: Principal;
  reviews: AllowListingSkip<
    Confidential<
      Default<Review[], []>,
      readonly [AnyOf<readonly [Me, UserRole<"baker">]>]
    >
  >;
  note: Confidential<Default<string, "start">, readonly [Me]>;
}

const add = handler<Review, State>(({ text }, s) => {
  s.reviews.push({ text });
});

const drop = handler<{ review: Review }, State>(({ review }, s) => {
  s.reviews.remove(review);
});

const discard = handler<{ review: Review }, State>(({ review }, s) => {
  if (s.reviews.includes(review)) s.reviews.remove(review);
});

const dropIfStale = handler<Review, State>(({ text }, s) => {
  const stale = s.reviews.some((review) => review.text === "Very stale");
  for (const review of s.reviews) {
    if (stale && review.text === text) s.reviews.remove(review);
  }
});

const dropIfNoted = handler<{ review: Review }, State>(({ review }, s) => {
  if (s.note !== "start") s.reviews.remove(review);
});

const extend = handler<Review, State>(({ text }, s) => {
  s.note = `${s.note} ${text}`;
});

export default pattern((s: PatternState<State>) => {
  const dropped = drop(s);
  const discarded = discard(s);
  const droppedIfNoted = dropIfNoted(s);
  return {
    add: add(s),
    dropIfStale: dropIfStale(s),
    extend: extend(s),
    [UI]: (
      <div>
        <p role="status" aria-label="Note">{s.note}</p>
        {listWithSkip(s.reviews).map((review) => (
          <div>
            <p role="note" aria-label="Review">{review.text}</p>
            <button
              type="button"
              aria-label={`Drop ${review.text}`}
              onClick={() => dropped({ review })}
            >
              Drop
            </button>
            <button
              type="button"
              aria-label={`Discard ${review.text}`}
              onClick={() => discarded({ review })}
            >
              Discard
            </button>
            <button
              type="button"
              aria-label={`Drop ${review.text} if noted`}
              onClick={() => droppedIfNoted({ review })}
            >
              Drop if noted
            </button>
          </div>
        ))}
      </div>
    ),
  };
});
