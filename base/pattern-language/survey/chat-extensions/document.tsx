// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A document supplies live fields for bindings and overrides. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  handler,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

/** Document fields whose labels follow the source bindings. */
interface Input {
  /** Title offered to readers. */
  title: string;

  /** Time of the last rename. */
  activity: number;

  /** Principals allowed to change the title. */
  editors: Principal[];
}

const rename = handler<{ title: string }, Input>(
  ({ title }, state, { issuer, time }) => {
    if (!state.editors.includes(issuer)) throw new Error("Rename refused.");
    state.title = title;
    state.activity = Math.max(time, state.activity + 1);
  },
);

/** Editable source for a link or a redirected summary. */
export const Document = pattern((state: PatternState<Input>) => ({
  title: state.title,
  activity: state.activity,
  rename: rename(state),
}));
