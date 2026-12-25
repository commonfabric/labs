// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Shows every member the controls that the room shows only to an author. */

import {
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

import {
  type Chat,
  obliterate,
  react,
  retitle,
  retitleThread,
  saveEdit,
  select,
  submit,
} from "./rows.tsx";

const write = handler<string, Pick<Chat, "draft">>((draft, s) => {
  s.draft = draft;
});

const revise = handler<string, Pick<Chat, "revision">>((text, s) => {
  s.revision = text;
});

/** The handlers' own checks are all that protects a message here. */
export const Open = pattern((s: PatternState<Chat>) => {
  const post = submit(s);
  const save = saveEdit(s);
  return {
    write: write(s),
    revise: revise(s),
    select: select(s),
    messages: s.messages,
    // The policies on a room's rows name these writers.
    obliterate: obliterate(s),
    react: react(s),
    retitle: retitle(s),
    retitleThread: retitleThread(s),
    [UI]: (
      <div>
        <button
          type="button"
          data-ui-pattern="FabriChat"
          data-ui-event-integrity="FabriChat"
          data-ui-action="Post"
          onClick={() => post({ erase: false, inThread: false })}
        >
          Send
        </button>
        <button
          type="button"
          data-ui-pattern="FabriChat"
          data-ui-event-integrity="FabriChat"
          data-ui-action="Delete"
          onClick={() => post({ erase: true, inThread: false })}
        >
          Delete
        </button>
        {s.messages.map((message) => (
          <button
            type="button"
            data-ui-pattern="FabriChat"
            data-ui-event-integrity="FabriChat"
            data-ui-action="Edit"
            onClick={() => save({ message })}
          >
            Save
          </button>
        ))}
      </div>
    ),
  };
});
