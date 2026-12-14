# Summary Index Tester

The
[original test](../../../patterns/examples/summary-index-tester/summary-index-tester.test.tsx)
has seven assertion steps. It supplies two writable pieces to the browser and
opens the standalone tester in a space without an index.

| Original step                         | Native case                             | Observation                                                                             |
| ------------------------------------- | --------------------------------------- | --------------------------------------------------------------------------------------- |
| 1 and 6, named and counts every entry | [filter](summary-index-tester.test.tsx) | Name, two entries and two results initially and after clearing the field                |
| 2, lists every entry with its piece   | filter                                  | Ordered row text, two distinct link controls, both cell texts and the ordered summaries |
| 3, summary match                      | filter                                  | `COAST` leaves the train summary, one result and two entries                            |
| 4, name match                         | filter                                  | `grocer` leaves the grocery summary                                                     |
| 5, nothing matches                    | filter                                  | `zebra` leaves an empty table body, zero results and neither link                       |
| 7, no index                           | [absent](absent.test.tsx)               | Standalone name, zero entries, empty summaries and an empty table body                  |

[sessions](summary-index-tester.test.tsx) also checks duplicate names, a
whitespace query, reader visibility and two sessions of one principal. Empty
fills on unbound controls require a unique match in the active projection. Fills
on the search field dispatch its input handler.

The supplied [browser](browser.tsx) takes the writable pieces as ordered rows.
Each row holds its own name and summary and is the target of its link. The
[standalone view](main.tsx) reads the space's `summaryIndex` offer as entries
with a separate `InstanceRef` for each piece. It identifies an unavailable
index, and reads the rows only when ready. A one-row text area filters on each
input event and keeps its query in the session. No handler edits the index.

Native tests cover the supplied rows and the absent offer. A populated
cross-instance offer, link navigation, and browser delivery remain unverified. A
literal object cannot supply an instance reference in native setup. The
following plain evaluation checks the actual link tags and reference identity
after every query in both views. Run
`deno test -A --frozen --doc --shuffle=$(deno task -q test-seed) patterns-row/examples/summary-index-tester/PARITY.md`
from the repository root.

```js
import { assertEquals, assertStrictEquals } from "@std/assert";

import { createPatternProgram } from "../../../base/pattern-compiler/src/lower/source.ts";
import {
  fixtureView,
  runPlainProbe,
} from "../../../base/pattern-compiler/test/harness/plain-module.ts";

const root = "/patterns-row/examples/summary-index-tester/";
for (const file of ["browser.tsx", "main.tsx"]) {
  const entry = root + file;
  const files = Object.fromEntries(
    [entry, root + "search.ts"].map(
      (path) => [path, Deno.readTextFileSync("." + path)],
    ),
  );
  const program = createPatternProgram(files, entry);
  const pieces = [{ name: "Groceries", summary: "Milk, eggs and bread" }, {
    name: "Trip plan",
    summary: "Train to the coast",
  }];
  const state = {
    entries: file === "main.tsx"
      ? pieces.map((p) => ({ ...p, piece: p }))
      : pieces,
    query: "",
  };
  const view = () =>
    runPlainProbe(program, entry, {
      name: "default",
      observe(mod) {
        return fixtureView(mod.default(state)).props.children;
      },
    });
  for (
    const [query, indices] of [
      ["", [0, 1]],
      ["  COAST ", [1]],
      ["grocer", [0]],
      ["zebra", []],
      ["", [0, 1]],
    ]
  ) {
    view()[2].props.onInput({ value: query });
    const rows = view().at(-1).props.children[1].props.children;
    assertEquals(rows.length, indices.length);
    for (let i = 0; i < indices.length; i++) {
      const [cell, summary] = rows[i].props.children;
      const link = cell.props.children;
      assertEquals(link.tag, "cf-cell-link");
      assertStrictEquals(link.props.$cell, pieces[indices[i]]);
      assertEquals(summary.props.children, pieces[indices[i]].summary);
    }
  }
  console.log(file, "PASS 5 queries, exact link identity");
}
```
