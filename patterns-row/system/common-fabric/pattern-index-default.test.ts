/** Checks the index request and the Markdown visible to its caller. */

import { mock, test, wait } from "@commonfabric/pattern-language/test";

import listPatternIndex from "./list-pattern-index.ts";

/** The server index is used when the viewer has no selection. */
export const serverIndex =
  test("reads and reuses the default pattern index", (t) => {
    const viewer = t.owner("Ada");
    const index = listPatternIndex({});
    return [
      mock("http", { ok: "# Pattern index\n- counter" }),
      viewer.sees(index.url, "/api/patterns/index.md"),
      viewer.sees(index.pending, true),
      viewer.sees(index.result, undefined),
      viewer.sees(index.error, undefined),
      wait(1),
      viewer.sees(index.pending, false),
      viewer.sees(index.result, "# Pattern index\n- counter"),
      viewer.sees(index.error, undefined),
      wait(1),
      viewer.sees(index.result, "# Pattern index\n- counter"),
      viewer.sees(index.pending, false),
    ];
  });

/** The request uses the URL bound to the wish. */
export const selectedIndex = test("reads a supplied pattern index", (t) => {
  const viewer = t.owner("Ada");
  const index = listPatternIndex({
    patternIndex: { url: "/custom/patterns.md" },
  });
  return [
    mock("http", { ok: "# Custom index" }),
    viewer.sees(index.url, "/custom/patterns.md"),
    viewer.sees(index.pending, true),
    viewer.sees(index.result, undefined),
    wait(1),
    viewer.sees(index.pending, false),
    viewer.sees(index.result, "# Custom index"),
    viewer.sees(index.error, undefined),
    wait(1),
    viewer.sees(index.result, "# Custom index"),
  ];
});

/** An empty pointer uses the default URL. An empty document yields no index. */
export const empty =
  test("omits the result for an empty pattern index", (t) => {
    const viewer = t.owner("Ada");
    const index = listPatternIndex({ patternIndex: { url: "" } });
    return [
      mock("http", { ok: "" }),
      viewer.sees(index.url, "/api/patterns/index.md"),
      viewer.sees(index.pending, true),
      wait(1),
      viewer.sees(index.pending, false),
      viewer.sees(index.result, undefined),
      viewer.sees(index.error, undefined),
    ];
  });

/** A failed request leaves the result absent. */
export const failed = test("reports a pattern index timeout", (t) => {
  const viewer = t.owner("Ada");
  const index = listPatternIndex({ patternIndex: {} });
  return [
    mock("http", { error: "Timeout" }),
    viewer.sees(index.url, "/api/patterns/index.md"),
    viewer.sees(index.pending, true),
    viewer.sees(index.result, undefined),
    wait(1),
    viewer.sees(index.pending, false),
    viewer.sees(index.error, "Timeout"),
    viewer.sees(index.result, undefined),
    wait(1),
    viewer.sees(index.error, "Timeout"),
    viewer.sees(index.result, undefined),
  ];
});

/** A URL outside the installed destination cannot supply an index. */
export const destination =
  test("refuses an absolute pattern index URL", (t) => {
    const viewer = t.owner("Ada");
    const index = listPatternIndex({
      patternIndex: { url: "https://example.org/patterns.md" },
    });
    return [
      mock("http", { ok: "# Unexpected index" }),
      viewer.sees(index.pending, false),
      viewer.sees(index.error, "Destination"),
      viewer.sees(index.result, undefined),
      wait(1),
      viewer.sees(index.result, undefined),
      viewer.sees(index.error, "Destination"),
    ];
  });

/** The connector can fail to decode the document as text. */
export const decode =
  test("returns no pattern index on a decode error", (t) => {
    const viewer = t.owner("Ada");
    const index = listPatternIndex({});
    return [
      mock("http", { error: "Decode" }),
      viewer.sees(index.pending, true),
      viewer.sees(index.result, undefined),
      wait(1),
      viewer.sees(index.pending, false),
      viewer.sees(index.error, "Decode"),
      viewer.sees(index.result, undefined),
    ];
  });
