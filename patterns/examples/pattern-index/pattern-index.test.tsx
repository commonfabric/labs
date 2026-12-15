/** Exercises both directions of the shared index binding. */

import { field, test } from "@commonfabric/pattern-language/test";

import PatternIndexUrl from "./main.tsx";

/** External changes and typing both update the URL and piece name. */
export const address = test("edits the default index address", (t) => {
  const owner = t.owner("Ada");
  const writer = t.writer("Ben");
  const reader = t.reader("Cam");
  const index = PatternIndexUrl({});
  return [
    owner.sees(index.url, "/api/patterns/index.md"),
    owner.sees(index.name, "Pattern Index: /api/patterns/index.md"),
    writer.sends(index.edit, {
      value: "https://example.test/patterns/index.md",
    }),
    owner.sees(index.url, "https://example.test/patterns/index.md"),
    owner.sees(
      index.name,
      "Pattern Index: https://example.test/patterns/index.md",
    ),
    owner.fills(field("Pattern index URL"), "/local"),
    reader.sees(index.url, "/local"),
    reader.sees(index.name, "Pattern Index: /local"),
    reader.sends(index.edit, { value: "different" }).refused("policy"),
    writer.sees(index.url, "/local"),
    writer.fills(field("Pattern index URL"), ""),
    owner.sees(index.url, ""),
    owner.sees(index.name, "Pattern Index: "),
  ];
});
