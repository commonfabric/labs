// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Only certified content belongs on the moderator line. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AllowListingSkip,
  type Confidential,
  type Integrity,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

import type { ModeratorAuthored, Participants } from "./interfaces.ts";

/** Stored announcement supplied with evidence at creation. */
interface Input {
  /** Membership bound by the conversation at creation. */
  participants: Principal[];

  /** Moderator-authored words visible to participants. */
  summary: Confidential<Integrity<string, ModeratorAuthored>, Participants>;

  /** Time of publication. */
  activity: Confidential<number, Participants>;
}

/** Read-only announcement preserving the stored field's integrity. */
export const Announcement = pattern((
  state: PatternState<AllowListingSkip<Input>>,
) => ({
  summary: state.summary,
  activity: state.activity,
}));
