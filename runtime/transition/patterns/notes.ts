/** Delivers personal notes to their named recipients. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type Principal,
} from "@commonfabric/pattern-language";

interface Message {
  name: string;
  text: string;
}
interface Note extends Message {
  person: Principal;
}
interface Chat {
  notes: Default<Note[], []>;
}

const deliver = handler<Note, Chat>(({ person, name, text }, state) => {
  if (text.trim() === "") throw new Error("Enter a note.");
  state.notes.push({ person, name, text });
});

// A named callback maps the filtered snapshot. Export a single array
// so the view does not disclose the stored rows' identifiers.
function message(row: Note) {
  return { name: row.name, text: row.text };
}

/** Keeps the recipient check on the server side of the view. */
export const Notes = pattern((s: PatternState<Chat>, { viewer }) => {
  const notes = s.notes.filter((row) => viewer === row.person);
  return {
    notes: notes.map(message),

    deliver: deliver(s),
  };
});
