// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A text panel a Loom makes in its own space, so every member can open it. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface NoteInput {
  title: Default<string, "Note">;
  text: Default<string, "">;
}

/** The note exposes its own title independently of the panel label. */
interface Shown {
  title: string;
}

/** A writer of the Loom's space edits the text in place. */
const edit = handler<{ detail: { value: string } }, Pick<NoteInput, "text">>(
  ({ detail }, state) => {
    state.text = detail.value;
  },
);

export const Note = pattern<NoteInput, Shown>((
  state: PatternState<NoteInput>,
) => ({
  title: state.title,
  [UI]: (
    <section>
      <h3>{state.title}</h3>
      <cf-markdown content={state.text} />
      <cf-input
        aria-label="Note text"
        value={state.text}
        oncf-input={edit(state)}
      />
    </section>
  ),
}));

export default Note;
