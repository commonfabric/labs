/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Shows the summary index offered by the space, including its piece links. */

import {
  type InstanceRef,
  isReady,
  pattern,
  type PatternState,
  UI,
  type Wish,
} from "@commonfabric/pattern-language";

import { matches, type Piece, type Search, search } from "./search.ts";

interface Entry {
  name: string;
  summary: string;
  piece: InstanceRef<Piece>;
}

type Tester = {
  query: Search["query"];
  entries: Wish<Entry[], "space", "summaryIndex">;
};

/** The space index supplies the reference associated with each summary. */
export default pattern((s: PatternState<Tester>) => {
  const count = isReady(s.entries) ? s.entries.length : 0;
  const summaries = isReady(s.entries)
    ? s.entries.filter((e) => matches(e.name, e.summary, s.query)).map((e) =>
      e.summary
    )
    : [];
  return {
    name: "Summary Index Tester",
    summaries,
    [UI]: (
      <section style="display:grid;gap:1rem;padding:1rem">
        <h2>Summary Index Tester</h2>
        <strong role="status">Index: {count} entries</strong>
        <textarea
          rows={1}
          aria-label="Search summaries"
          placeholder="Search summaries..."
          value={s.query}
          onInput={search(s)}
        />
        <span role="status">Showing {summaries.length} results</span>
        {!isReady(s.entries) && <p role="status">Index unavailable</p>}
        <table>
          <thead>
            <tr>
              <th>Name</th>
              <th>Summary</th>
            </tr>
          </thead>
          <tbody role="rowgroup">
            {isReady(s.entries) &&
              s.entries.filter((e) => matches(e.name, e.summary, s.query)).map(
                (e) => (
                  <tr>
                    <td>
                      <cf-cell-link
                        role="link"
                        aria-label={e.name}
                        $cell={e.piece}
                      />
                    </td>
                    <td role="cell">{e.summary}</td>
                  </tr>
                ),
              )}
          </tbody>
        </table>
      </section>
    ),
  };
});
