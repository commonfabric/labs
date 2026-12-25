/** Reads the text that a page shows for a list and for a condition. */

import { control, test } from "@commonfabric/pattern-language/test";

import Subject from "./list-as-child.tsx";

export const shown = test("shows each value in its place", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({
    tags: ["red", "blue"],
    more: ["a", 1],
    rows: [{ name: "Ben" }, { name: "Cleo" }],
    open: true,
    title: "Plums",
    note: "",
  });
  const empty = Subject({});
  return [
    owner.sees(control("h1", "", subject).textContent, "redblue"),
    owner.sees(control("h2", "", subject).textContent, "a1"),
    owner.sees(control("h3", "", subject).textContent, "Ben;Cleo;"),
    owner.sees(control("h4", "", subject).textContent, "red!blue!"),
    owner.sees(control("h5", "", subject).textContent, "Plumsredblue"),
    owner.sees(control("h6", "", subject).textContent, "PlumsBenCleo"),
    owner.sees(control("p", "", subject).textContent, "52Ben!Cleo"),
    owner.sees(control("h1", "", empty).textContent, ""),
    owner.sees(control("h2", "", empty).textContent, ""),
    owner.sees(control("h5", "", empty).textContent, "closed"),
    owner.sees(control("h6", "", empty).textContent, "no titleno note"),
    owner.sees(control("p", "", empty).textContent, "no tags"),
  ];
});
