/** Reads the text that a page shows for a list. */

import { control, test } from "@commonfabric/pattern-language/test";

import Subject from "./list-as-child.tsx";

export const shown = test("shows the items one after the other", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({
    tags: ["red", "blue"],
    more: ["a", 1],
    rows: [{ name: "Ben" }, { name: "Cleo" }],
  });
  const empty = Subject({});
  return [
    owner.sees(control("h1", "", subject).textContent, "redblue"),
    owner.sees(control("h2", "", subject).textContent, "a1"),
    owner.sees(control("h3", "", subject).textContent, "Ben;Cleo;"),
    owner.sees(control("h4", "", subject).textContent, "red!blue!"),
    owner.sees(control("h1", "", empty).textContent, ""),
    owner.sees(control("h2", "", empty).textContent, ""),
  ];
});
