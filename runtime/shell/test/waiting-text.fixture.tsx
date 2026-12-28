// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type TrustedActionWrite,
  UI,
} from "@commonfabric/pattern-language";

interface Note {
  text: string;
}
interface Notes {
  title: Default<string, "Notes">;
  notes: Default<Note[], []>;
  posted: TrustedActionWrite<Default<Note[], []>, typeof post, "Post", "Notes">;
  draft: PerSession<Default<string, "">>;
}

const edit = handler<{ detail: { value: string } }, Notes>(
  ({ detail }, s) => {
    s.draft = detail.value;
  },
);

const send = handler<void, Notes>((_, s) => {
  s.notes.push({ text: s.draft });
  s.draft = "";
});

const post = handler<void, Notes>((_, s) => {
  s.posted.push({ text: s.draft });
  s.draft = "";
});

/**
 * Shows the text that a press sends until the server has answered. The second
 * button is reviewed: its press is signed with the title that it discloses.
 */
export default pattern((s: PatternState<Notes>) => ({
  [UI]: (
    <section>
      <h1>{s.title}</h1>
      <cf-input value={s.draft} oncf-input={edit(s)} />
      <button
        type="button"
        data-pending-group="note"
        data-pending-text={s.draft}
        onClick={send(s)}
      >
        Send
      </button>
      <button
        type="button"
        data-ui-action="Post"
        data-ui-pattern="Notes"
        data-ui-event-integrity="Notes"
        discloses={[s.title]}
        data-pending-group="note"
        data-pending-text={s.draft}
        onClick={post(s)}
      >
        Post
      </button>
      <span data-pending-output="note" />
      {s.notes.map((note) => <p>{note.text}</p>)}
      {s.posted.map((note) => <p>{note.text}</p>)}
    </section>
  ),
}));
