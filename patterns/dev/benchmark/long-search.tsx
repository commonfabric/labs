// PATTERN TIER: fixture — scaffolding that pins a bug or drives the
// runtime. Do not copy from this file. Tiers: patterns/README.md
/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * A page that shows 20 hits of a search in a long list, for `deno task
 * bench-pages`. The list itself is not on the page, so the page needs the rows
 * of the hits and no others.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerUser,
  searchText,
  UI,
} from "@commonfabric/pattern-language";

interface Note {
  title: string;
}

interface State {
  notes: Default<Note[], []>;
  /** Each person searches for a word of their own. */
  query: PerUser<Default<string, "word1">>;
  /** The page shows this count to its owner only. */
  presses: PerUser<Default<number, 0>>;
}

const addHundred = handler<{ prefix: string }, State>(({ prefix }, s) => {
  for (let n = 1; n <= 100; n += 1) {
    s.notes.push({ title: `Note ${prefix}.${n} has word${n % 10}` });
  }
});

const search = handler<{ word: string }, State>(({ word }, s) => {
  s.query = word;
});

const press = handler<void, State>((_, s) => {
  s.presses += 1;
});

/** Shows the first 20 hits. */
export default pattern((s: PatternState<State>) => {
  const setQuery = search(s);
  return {
    name: "Long search",
    addHundred: addHundred(s),
    search: setQuery,
    presses: s.presses,
    [UI]: (
      <main style="display:grid;gap:1rem;padding:1rem">
        <h2>Long search</h2>
        <button type="button" aria-label="Count for me" onClick={press(s)}>
          Pressed {s.presses} times
        </button>
        <button
          type="button"
          aria-label="Search for word7"
          onClick={() => setQuery({ word: "word7" })}
        >
          word7
        </button>
        <button
          type="button"
          aria-label="Search for word1"
          onClick={() => setQuery({ word: "word1" })}
        >
          word1
        </button>
        <ul style="display:grid;gap:0.5rem;padding:0">
          {searchText(s.notes, s.query, { fields: (note) => [note.title] })
            .slice(0, 20)
            .map((hit) => <li>{hit.row.title}</li>)}
        </ul>
      </main>
    ),
  };
});
