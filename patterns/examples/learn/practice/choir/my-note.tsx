/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The viewer's own note on one song. It is a part of its own because it is
 * private: once a row of the page has looked at a private value, all that the
 * row computes afterwards counts as private too. A `cf-button` refuses a private
 * name, and then the server refuses the whole page. Here only this part looks at
 * the notes, and the row with its buttons does not.
 */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import type { Note, Song } from "./choir.ts";

export const MyNote = pattern(
  (p: PatternState<{ song: Song; notes: Note[] }>) => {
    const note = p.notes.find((one) => one.song === p.song.number);
    return {
      [UI]: (
        <div style="display:contents">
          {note !== undefined && (
            <p
              role="note"
              aria-label="Your note"
              style="margin:0;padding:0.5rem 0.75rem;border-left:3px solid var(--cf-theme-color-accent);white-space:pre-line;overflow-wrap:anywhere"
            >
              {note.text}
            </p>
          )}
        </div>
      ),
    };
  },
);
