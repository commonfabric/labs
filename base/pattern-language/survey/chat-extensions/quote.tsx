// @jsxImportSource @commonfabric/pattern-language
// @jsxImportSourceTypes @commonfabric/pattern-language

/** Quotations follow the original words through edits. */

// deno-lint-ignore cf-package/no-self-import -- This survey exercises the public authoring entry point.
import {
  type Default,
  handler,
  isUnavailable,
  pattern,
  type PatternState,
  type PerSession,
  type TextRange,
  UI,
} from "@commonfabric/pattern-language";

import type { ReactionInput } from "./interfaces.ts";

/** State of one quotation. */
interface Input extends ReactionInput {
  /** Words to locate in the opening session. */
  words: PerSession<Default<string, "">>;

  /** Persistent range in the referenced body. */
  range?: TextRange;
}

const edit = handler<{ detail: { value: string } }, Input>(
  ({ detail }, state) => {
    if (state.range !== undefined) throw new Error("Quote already published.");
    state.words = detail.value;
  },
);

const quote = handler<void, Input>((_, state) => {
  const { message, range } = state;
  const words = state.words.trim();
  const text = message.text;
  if (
    text === undefined || isUnavailable(text) ||
    words === "" ||
    range !== undefined
  ) throw new Error("Enter words from a message with text.");
  const from = text.indexOf(words);
  if (from < 0) throw new Error("Words not found in the message.");
  // RULING-PENDING(LABEL-95) The range keeps the label of its source.
  state.range = text.range(from, from + words.length, text.version);
  state.publish();
  state.words = "";
});

/** Publishes the first matching range and renders its current contents. */
export const Quote = pattern((state: PatternState<Input>) => {
  const { range, message } = state;
  const text = message.text;
  return {
    [UI]: range === undefined
      ? (
        <section>
          <cf-input
            aria-label="Words"
            value={state.words}
            oncf-input={edit(state)}
          />
          <button type="button" onClick={quote(state)}>Quote</button>
        </section>
      )
      : (
        <blockquote>
          {text !== undefined && !isUnavailable(text) &&
              !isUnavailable(range)
            ? text.slice(range.from, range.to)
            : ""}
        </blockquote>
      ),
  };
});
