// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Checks a single boundary of the FabriChat composition contract. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  pattern,
  type PatternRef,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Input {
  editor: PatternRef<{ text: string }, { title: string }>;
}

export const Slot = pattern((s: PatternState<Input>) => {
  const Editor = s.editor;
  return { [UI]: <Editor text="Reply" /> };
});
