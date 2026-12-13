// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Exercises first delivery of a child instance passed through a Home slot. */

import {
  type Default,
  type InstanceRef,
  pattern,
  type PatternState,
  UI,
} from "@commonfabric/pattern-language";

interface Piece {
  title: string;
  summary: string;
}

/** A provider whose two holes depend on its input. */
export const Note = pattern((s: PatternState<Piece>) => ({
  title: s.title,
  summary: s.summary,
  [UI]: (
    <article>
      <strong>{s.title}</strong>
      <p>{s.summary}</p>
    </article>
  ),
}));

/** Mounts a piece without naming its provider. */
export const Preview = pattern((
  s: PatternState<{ item: InstanceRef<Piece> }>,
) => ({
  [UI]: <section>{s.item}</section>,
}));

/** Supplies a note to the open slot on the first screen. */
export const Directory = pattern(
  (s: PatternState<{ title: Default<string, "Seed bank"> }>) => {
    const note = Note({ title: s.title, summary: "Carrot seeds" });
    return {
      [UI]: (
        <div>
          <Preview item={note} />
        </div>
      ),
    };
  },
);

export default Directory;
