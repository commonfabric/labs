/** Checks the standalone view in a space without a summary index. */

import { control, test } from "@commonfabric/pattern-language/test";

import Tester from "./main.tsx";

/** The standalone tester opens without an index. */
export const absent =
  test("shows zero entries when the space offers no index", (t) => {
    const a = t.owner("Ada");
    const tester = Tester({});
    return [
      a.sees(tester.name, "Summary Index Tester"),
      a.fills(control("status", "Index: 0 entries"), ""),
      a.fills(control("status", "Showing 0 results"), ""),
      a.sees(tester.summaries, []),
      a.fills(control("rowgroup", ""), ""),
    ];
  });
