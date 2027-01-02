/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** A poem made of word magnets, as on the door of a fridge. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

interface State {
  title: Default<string, "A poem">;
  line: string[];
}

const addWord = handler<{ word: string }, State>(({ word }, s) => {
  if (s.line.length >= 16) throw new Error("The poem is full.");
  s.line = [...s.line, word];
});

const takeWord = handler<void, State>((_, s) => {
  s.line = s.line.slice(0, -1);
});

const MAGNET =
  "padding:0.25rem 0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:3px;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);box-shadow:0 1px 2px rgba(0,0,0,0.25)";

export const Poem = pattern((s: PatternState<State>) => {
  const words = [
    "the",
    "a",
    "cat",
    "moon",
    "soup",
    "dreams",
    "sings",
    "of",
    "under",
    "warm",
    "sleepy",
    "and",
  ];
  return {
    title: s.title,
    text: s.line.join(" "),
    addWord: addWord(s),
    [TITLE]: s.title,
    [UI]: (
      <section style="display:grid;gap:0.75rem">
        <p
          aria-label={`The poem: ${s.line.join(" ")}`}
          style="display:flex;flex-wrap:wrap;justify-content:center;gap:0.375rem;min-height:5rem;margin:0;font-size:1.25rem"
        >
          {s.line.map((word) => <span style={MAGNET}>{word}</span>)}
        </p>
        <div style="display:flex;flex-wrap:wrap;gap:0.25rem">
          {words.map((word) => (
            <cf-button
              size="sm"
              variant="outline"
              onClick={() => addWord(s)({ word })}
            >
              {word}
            </cf-button>
          ))}
          <cf-button size="sm" variant="ghost" onClick={takeWord(s)}>
            Take one off
          </cf-button>
        </div>
      </section>
    ),
  };
});
