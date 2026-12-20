/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Searches named pieces in order, keeping each result linked to its source. */

import { pattern, type PatternState, UI } from "@commonfabric/pattern-language";

import { matches, type Piece, type Search, search } from "./search.ts";

type Browser = { query: Search["query"]; entries: Piece[] };

/** Browses a supplied collection of named, writable rows. */
export default pattern((s: PatternState<Browser>) => {
  const filtered = s.entries.filter((e) => matches(e.name, e.summary, s.query));
  return {
    name: "Summary Index Tester",
    summaries: filtered.map((e) => e.summary),
    [UI]: (
      <section style="display:grid;gap:1rem;padding:1rem">
        <h2>Summary Index Tester</h2>
        <strong role="status">Index: {s.entries.length} entries</strong>
        <textarea
          rows={1}
          aria-label="Search summaries"
          placeholder="Search summaries..."
          value={s.query}
          onInput={search(s)}
        />
        <span role="status">Showing {filtered.length} results</span>
        <table>
          <thead>
            <tr>
              <th>Name</th>
              <th>Summary</th>
            </tr>
          </thead>
          <tbody role="rowgroup">
            {filtered.map((piece) => (
              <tr>
                <td>
                  <cf-cell-link
                    role="link"
                    aria-label={piece.name}
                    $cell={piece}
                  />
                </td>
                <td role="cell">{piece.summary}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
    ),
  };
});
