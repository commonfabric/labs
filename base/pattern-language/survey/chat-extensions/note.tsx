// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Selections and comments refer to versions of one shared text. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Confidential,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type Principal,
  type Text,
  type TextRange,
  UI,
} from "@commonfabric/pattern-language";

import type { Private } from "./interfaces.ts";

/** Readers of this note, including its presence and anchors. */
type Readers = readonly [
  {
    type: "https://commonfabric.org/cfc/atom/User";
    subject: { input: "readers" };
  },
];

/** Comment attached to a span, even when that span becomes empty. */
interface Comment {
  /** Acting principal of the comment event. */
  author: Principal;

  /** Comment supplied by that principal. */
  words: string;

  /** Persistent range in the note. */
  range: TextRange;
}

/** Shared editor state with session-local comment composition. */
interface Input {
  /** Readers allowed to edit and annotate. */
  readers: Principal[];

  /** Versioned source of the body and its first line. */
  text: Confidential<Text, Readers>;

  /** Annotations visible to readers. */
  comments: Confidential<Default<Comment[], []>, Readers>;

  /** Current nonempty selection, anchored when reported. */
  selection?: PerSession<Private<TextRange>>;

  /** Words for the next comment. */
  draft: PerSession<Private<Default<string, "">>>;
}

/** Selection against the editor’s confirmed version. */
type Selection = {
  detail: {
    from: number;
    to: number;
    version: number;
    hasUnconfirmedBefore: boolean;
  };
};

const select = handler<Selection, Input>(({ detail }, state, { issuer }) => {
  if (!state.readers.includes(issuer)) throw new Error("Selection refused.");
  const { from, to, version, hasUnconfirmedBefore } = detail;
  // RULING-PENDING(LABEL-95) Selection offsets depend on the source text.
  state.selection = from >= to || hasUnconfirmedBefore
    ? undefined
    : state.text.range(from, to, version);
});

const edit = handler<{ detail: { value: string } }, Input>(
  ({ detail }, state, { issuer }) => {
    if (!state.readers.includes(issuer)) throw new Error("Comment refused.");
    state.draft = detail.value;
  },
);

const comment = handler<void, Input>((_, state, { issuer }) => {
  const range = state.selection;
  if (
    !state.readers.includes(issuer) || range === undefined ||
    state.draft.trim() === ""
  ) throw new Error("Select words and enter a comment.");
  state.comments.push({ author: issuer, words: state.draft, range });
  state.draft = "";
  state.selection = undefined;
});

const stamp = handler<void, Input>((_, state, { issuer, time }) => {
  if (!state.readers.includes(issuer)) throw new Error("Stamp refused.");
  const date = new Date(time * 1000).toISOString().slice(0, 10);
  state.text.applyChanges([{ from: 0, to: 0, insert: date + "\n" }]);
});

/** Collaborative body with versioned highlights and edits from handlers. */
export const Note = pattern((state: PatternState<Input>, { viewer }) => ({
  text: state.text,
  summary: state.text.split("\n", 1)[0],
  activity: state.text.version,
  comment: comment(state),
  stamp: stamp(state),
  [UI]: (
    <section>
      {state.readers.includes(viewer)
        ? (
          <div>
            <cf-code-editor
              $value={state.text}
              oncf-selection-change={select(state)}
              highlights={state.comments.map((row) => ({
                range: row.range,
                active: true,
              }))}
            >
              {state.comments.map((row) => (
                <p data-from={row.range.from} data-to={row.range.to}>
                  {row.words}
                </p>
              ))}
            </cf-code-editor>
            <cf-input
              aria-label="Comment"
              value={state.draft}
              oncf-input={edit(state)}
            />
            <button type="button" onClick={comment(state)}>Comment</button>
            <button type="button" onClick={stamp(state)}>Stamp</button>
          </div>
        )
        : <p>Unavailable</p>}
    </section>
  ),
}));
