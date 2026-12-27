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

  /** Participant-readable outside address of the image. */
  source: Confidential<string, Participants>;

  /** Time of publication. */
  activity: Confidential<number, Participants>;
}

/** Links to an outside image by its stored caption. */
export const Image = pattern((
  state: PatternState<AllowListingSkip<Input>>,
) => ({
  summary: state.caption,
  activity: state.activity,
  [UI]: (
    <div>
      <a href={state.source}>{state.caption}</a>
    </div>
  ),
}));
