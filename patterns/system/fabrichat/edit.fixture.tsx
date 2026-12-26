/** Isolates editor selection and completion from the signed body write. */

import {
  handler,
  pattern,
  type PatternState,
} from "@commonfabric/pattern-language";

import {
  type Chat,
  finishEdit,
  obliterate,
  react,
  retitle,
  retitleThread,
  saveEdit,
  submit,
} from "./rows.tsx";

const open = handler<{ index: number; text: string }, Chat>(
  ({ index, text }, s) => {
    s.revision = text;
    s.editing = s.messages.at(index);
  },
);
const complete = handler<{ index: number }, Chat>(({ index }, s) => {
  const target = s.messages.at(index);
  if (target !== undefined) finishEdit(s, target);
});

/** Delivers a row completion independently of the editor being observed. */
export const Edits = pattern((s: PatternState<Chat>) => ({
  open: open(s),
  submit: submit(s),
  save: saveEdit(s),
  obliterate: obliterate(s),
  react: react(s),
  retitle: retitle(s),
  retitleThread: retitleThread(s),
  complete: complete(s),
  editing: s.editing?.stamp,
  revision: s.revision,
  rows: s.messages.map((m) => ({ edited: m.edited })),
}));
