// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A late-loaded body brings its own display. */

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

/** Stored sticker fields. */
interface Input {
  /** Membership bound by the conversation at creation. */
  participants: Principal[];

  /** Searchable description. */
  summary: Confidential<string, Participants>;

  /** Display glyph. */
  glyph: Confidential<string, Participants>;

  /** Time of publication. */
  activity: Confidential<number, Participants>;
}

/** Sticker with a distinct view and ordinary message exports. */
export const Sticker = pattern((
  state: PatternState<AllowListingSkip<Input>>,
) => ({
  summary: state.summary,
  activity: state.activity,
  [UI]: <span role="img" aria-label={state.summary}>{state.glyph}</span>,
}));
