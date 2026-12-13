// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** A closed interface for the portable attachment and composer check. */

// deno-lint-ignore cf-package/no-self-import -- Exercise the public authoring surface.
import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  UI,
} from "@commonfabric/pattern-language";

/** The closed set of pieces contains independent shapes. */
export interface Entry {
  title: string;
  body: { kind: "note"; text: string } | { kind: "poll"; votes: number } | {
    kind: "file";
    size: string;
  };
}

/** The adapter selects the representation by stored tag. */
export const Preview = pattern((s: PatternState<{ item: Entry }>) => ({
  [UI]: (
    <article>
      <strong>{s.item.title}</strong>
      {s.item.body.kind === "note"
        ? <p>{s.item.body.text}</p>
        : s.item.body.kind === "poll"
        ? <p>{s.item.body.votes} votes</p>
        : <p>{s.item.body.size}</p>}
    </article>
  ),
}));
interface Draft {
  root: Entry;
  draft: PerUser<Default<string, "">>;
}

const input = handler<{ detail: { value: string } }, Pick<Draft, "draft">>(
  ({ detail }, s) => {
    s.draft = detail.value;
  },
);

/** Each root has its own applied editor. */
export const ThreadEditor = pattern((s: PatternState<Draft>) => ({
  input: input(s),
  [UI]: (
    <aside>
      {s.root.title}
      <cf-textarea value={s.draft} oncf-input={input(s)} />
    </aside>
  ),
}));
