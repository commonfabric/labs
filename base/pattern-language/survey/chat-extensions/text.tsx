// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Plain messages rely on the host's fallback display. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

import type { Participants } from "./interfaces.ts";

/** Stored message fields available to participants. */
interface Input {
  /** Plain message or the target of a field override. */
  summary: Confidential<string, Participants>;

  /** Time of the post in seconds. */
  activity: Confidential<number, Participants>;
}

/** Plain body with both fields stored at the source. */
export const Text = pattern((state: PatternState<Input>) => ({
  summary: state.summary,
  activity: state.activity,
}));
