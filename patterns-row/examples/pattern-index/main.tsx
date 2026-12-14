/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Exposes the shared pattern index address for discovery and editing. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

/** Index configuration for the space. */
interface Input {
  /** Location of the #patternIndex document. */
  url: Default<string, "/api/patterns/index.md">;
}

const edit = handler<{ value: string }, Input>((e, s) => {
  s.url = e.value;
});

/** Keeps the displayed name and editable URL bound to one address. */
export const PatternIndexUrl = pattern((s: PatternState<Input>) => {
  const change = edit(s);
  return {
    name: `Pattern Index: ${s.url}`,
    url: s.url,
    edit: change,
    [UI]: (
      <label>
        Pattern index URL<input
          aria-label="Pattern index URL"
          value={s.url}
          onChange={change}
        />
      </label>
    ),
  };
});

export default PatternIndexUrl;
