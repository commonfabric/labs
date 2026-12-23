/** Collects reviews that only their author and the baker can read. */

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
  type PerSession,
  type Principal,
  TITLE,
  UI,
  type UserRole,
} from "@commonfabric/pattern-language";

/** The person who writes a review, and the baker. */
type Readers = readonly [
  AnyOf<
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: CurrentPrincipal;
      },
      UserRole<"baker">,
    ]
  >,
];

/** One customer's opinion. */
interface Review {
  text: string;
  stars: number;
}

/** Shared reviews and each tab's unsent text. */
interface State {
  /** Reads every review. Supplied when the pattern is installed. */
  baker: Principal;

  /** Lists may leave out the reviews that their viewer may not read. */
  reviews: AllowListingSkip<Confidential<Default<Review[], []>, Readers>>;

  /** Unsent text of this tab, as private as the review it becomes. */
  draft: PerSession<Confidential<Default<string, "">, Readers>>;
}

/** The labels on the event's fields go with the values into the stored row. */
type NewReview = {
  text: Confidential<string, Readers>;
  stars: Confidential<number, Readers>;
};

const edit = handler<{ detail: { value: string } }, State>(({ detail }, s) => {
  s.draft = detail.value;
});

const add = handler<NewReview, State>(({ text, stars }, s) => {
  if (stars !== 1 && stars !== 5) throw new Error("Give one or five stars.");
  s.reviews.push({ text, stars });
  s.draft = "";
});

export default pattern((s: PatternState<State>, { viewer }) => {
  const send = add(s);
  return {
    [TITLE]: "Bakery reviews",
    add: send,
    [UI]: (
      <cf-theme>
        <cf-input aria-label="Review" value={s.draft} oncf-input={edit(s)} />
        <button
          type="button"
          onClick={() => send({ text: s.draft, stars: 1 })}
        >
          One star
        </button>
        <button
          type="button"
          onClick={() => send({ text: s.draft, stars: 5 })}
        >
          Five stars
        </button>
        <ul>
          {listWithSkip(s.reviews).map((review) => (
            <li role="note" aria-label="Review">
              {review.stars} of 5: {review.text}
            </li>
          ))}
        </ul>
        {viewer === s.baker && (
          <p role="status" aria-label="Total">
            {s.reviews.reduce((sum, review) => sum + review.stars, 0)}
          </p>
        )}
      </cf-theme>
    ),
  };
});
