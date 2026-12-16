// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A text panel a Loom makes in its own space, so every member can open it. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
  type Verb,
} from "@commonfabric/pattern-language";

interface NoteInput {
  title: Default<string, "Note">;
  text: Default<string, "">;
}

/** What a Loom reads of a note it shows. */
export interface NoteView {
  title: string;
  text: string;
  edit: Verb<{ text: string }>;
}

const edit = handler<{ text: string }, Pick<NoteInput, "text">>(
  ({ text }, state) => {
    state.text = text;
  },
);

export const Note = pattern<NoteInput, NoteView>((
  state: PatternState<NoteInput>,
) => ({
  title: state.title,
  text: state.text,
  edit: edit(state),
  [UI]: (
    <section>
      <h3>{state.title}</h3>
      <cf-markdown content={state.text} />
    </section>
  ),
}));

export default Note;
