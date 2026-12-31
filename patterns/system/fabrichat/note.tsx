// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A shared note and its pin history in the room that created it. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface NoteInput {
  title: Default<string, "Field notes">;
  pinned: Default<boolean, false>;
  pinChanges: Default<number, 0>;
}

const toggle = handler<void, NoteInput>((_, s) => {
  s.pinned = !s.pinned;
  s.pinChanges = s.pinChanges + 1;
});

/** Labels a note independently of its Markdown content. */
export const Note = pattern((s: PatternState<NoteInput>) => ({
  title: s.title,
  pinChanges: s.pinChanges,
  toggle: toggle(s),
  [UI]: (
    <span>
      <strong
        title={s.title}
        style="display:inline-block;padding:3px 7px;border-radius:7px;font-size:12px;margin-right:5px;color:#215468;background-color:#dbf2f5"
      >
        {s.pinned ? "Note · Pinned" : "Note"}
      </strong>
    </span>
  ),
}));
