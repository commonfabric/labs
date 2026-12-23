/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import { Topics } from "./ui.tsx";

export const discussion =
  test("Readers observe a committed filing and its revision together", (t) => {
    const ada = t.owner("Ada");
    const ben = t.reader("Ben");
    const board = Topics({});
    return [
      ben.sees(board.revision, 0),
      ada.sends(board.file, {
        rows: [{
          author: "Ada",
          title: "Lunch",
          body: "Where",
          continuation: ["?"],
        }],
      }),
      ben.sees(board.revision, 1),
      ben.sees(board.topics, [{
        author: "Ada",
        title: "Lunch",
        number: 1,
        body: "Where",
        continuation: ["?"],
      }]),
      ada.sends(board.file, {
        rows: [{ author: "Ada", title: " ", body: "", continuation: [] }],
      }).refused("handler"),
      ben.sees(board.revision, 1),
    ];
  });

export const sharedLink =
  test("The open topic is shared with the page's URL, from the list and from a private search", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const board = Topics({});
    return [
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Lunch", body: "Where", continuation: [] },
          { author: "Ada", title: "Dinner", body: "When", continuation: [] },
        ],
      }),
      ben.sees(control("cf-url-param", "").value, ""),
      ben.presses(button("#1 Lunch · 0 comments")),
      ben.sees(control("cf-url-param", "").value, "1"),
      ada.sees(control("cf-url-param", "").value, ""),
      ben.fills(field("Search"), "dinner"),
      ben.presses(button("#2 Dinner · 0 comments")),
      ben.sees(control("cf-url-param", "").value, "2"),
    ];
  });
