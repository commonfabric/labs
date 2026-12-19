// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A link follows a live title and its source labels. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type AllowListingSkip,
  type InstanceRef,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

/** Minimum exports required of the linked document. */
interface Source {
  /** Label-bearing display value. */
  title: string;

  /** Time of the last source change. */
  activity: number;
}

/** Message whose fields come directly from another instance. */
export const Link = pattern((
  state: PatternState<AllowListingSkip<{ document: InstanceRef<Source> }>>,
) => ({
  summary: state.document.title,
  activity: state.document.activity,
}));
