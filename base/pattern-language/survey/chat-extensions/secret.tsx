// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Participants can see a post whose contents have a narrower audience. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AllowListingSkip,
  type AnyOf,
  type Confidential,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

/** Either participant in this private exchange. */
type Audience = readonly [
  AnyOf<
    readonly [
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: { input: "sender" };
      },
      {
        type: "https://commonfabric.org/cfc/atom/User";
        subject: { input: "recipient" };
      },
    ]
  >,
];

/** Message with confidential fields and ordinary occurrence membership. */
interface Input {
  /** Author bound by the creating event. */
  sender: Principal;

  /** Other reader. */
  recipient: Principal;

  /** Source of the first-line preview. */
  content: Confidential<string, Audience>;

  /** Ordering field protected like the preview. */
  activity: Confidential<number, Audience>;
}

/** Private preview derived from the sender's text. */
export const Secret = pattern(
  (state: PatternState<AllowListingSkip<Input>>) => {
    const summary: Confidential<string, Audience> =
      state.content.split("\n", 1)[0];
    return { summary, activity: state.activity };
  },
);
