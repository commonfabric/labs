/** Checks which rows the long list shows, and who sees each change. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import LongList from "./long-list.tsx";

export const longList = test("a long list shows its first rows", (t) => {
  const ann = t.owner("Ann");
  const ben = t.writer("Ben");
  const page = LongList({});
  return [
    ann.sends(page.addHundred, { prefix: "1" }),
    // Repeating the prefix adds a second batch outside the first 20 rows.
    ann.sends(page.addHundred, { prefix: "1" }),
    ann.sees(button("Mark 1.3", page).all["data-pending-group"], ["1.3"]),
    ann.sees(button("Mark 1.3", page).all["data-pending-text"], ["1.3: 1"]),
    ann.presses(button("Mark 1.3", page)),
    ann.sees(button("Mark 1.3", page).all["data-pending-text"], ["1.3: 2"]),
    ann.presses(button("Count for me", page)),
    ann.sees(control("span", "", page).all.textContent, [
      "1.1: 0",
      "1.2: 0",
      "1.3: 1",
      "1.4: 0",
      "1.5: 0",
      "1.6: 0",
      "1.7: 0",
      "1.8: 0",
      "1.9: 0",
      "1.10: 0",
      "1.11: 0",
      "1.12: 0",
      "1.13: 0",
      "1.14: 0",
      "1.15: 0",
      "1.16: 0",
      "1.17: 0",
      "1.18: 0",
      "1.19: 0",
      "1.20: 0",
    ]),
    ann.sees(page.presses, 1),
    ben.sees(page.presses, 0),
  ];
});
