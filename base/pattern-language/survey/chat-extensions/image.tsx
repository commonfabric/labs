// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A posted image exposes its caption through the message interface. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AllowListingSkip,
  type Confidential,
  pattern,
  type PatternState,
  type Principal,
  UI,
} from "@commonfabric/pattern-language";

import type { Participants } from "./interfaces.ts";

/** Image visible to conversation participants. */
interface Input {
  /** Membership bound by the conversation at creation. */
  participants: Principal[];

  /** Stored alternative text and searchable caption. */
  caption: Confidential<string, Participants>;

  /** Participant-readable image source. */
  source: Confidential<string, Participants>;

  /** Time of publication. */
  activity: Confidential<number, Participants>;
}

/** Captioned image whose fallback uses the stored caption. */
export const Image = pattern((
  state: PatternState<AllowListingSkip<Input>>,
) => ({
  summary: state.caption,
  activity: state.activity,
  [UI]: (
    <div>
      <img src={state.source} alt={state.caption} />
      <span>{state.caption}</span>
    </div>
  ),
}));
