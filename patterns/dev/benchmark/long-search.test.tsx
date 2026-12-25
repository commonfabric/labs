/** Checks which rows a search in a long list shows, and to whom. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import LongSearch from "./long-search.tsx";

const titles = (digit: number) =>
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9].map((ten) =>
    `Note 1.${ten * 10 + digit} has word${digit}`
  );

export const longSearch = test("a long search shows its hits", (t) => {
  const ann = t.owner("Ann");
  const ben = t.writer("Ben");
  const page = LongSearch({});
  return [
    ann.sends(page.addHundred, { prefix: "1" }),
    ann.sees(control("li", "", page).all.textContent, titles(1)),
    ann.presses(button("Search for word7", page)),
    ann.sees(control("li", "", page).all.textContent, titles(7)),
    ben.sees(control("li", "", page).all.textContent, titles(1)),
    ann.presses(button("Count for me", page)),
    ann.sees(page.presses, 1),
    ann.sees(control("li", "", page).all.textContent, titles(7)),
  ];
});
