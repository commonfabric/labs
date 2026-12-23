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

export const search =
  test("Search keeps the typed text and shows its matches until Activity is chosen", (t) => {
    const ada = t.owner("Ada");
    const board = Topics({});
    return [
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Lunch", body: "Where", continuation: [] },
          { author: "Ada", title: "Dinner", body: "When", continuation: [] },
        ],
      }),
      ada.sees(button("Activity")["aria-pressed"], true),
      ada.fills(field("Search"), " LUN "),
      ada.sees(field("Search").value, " LUN "),
      ada.sees(button("Words")["aria-pressed"], true),
      ada.sees(button("#1 Lunch · 0 comments").count, 1),
      ada.sees(button("#2 Dinner · 0 comments").count, 0),
      ada.presses(button("Activity")),
      ada.sees(field("Search").value, " LUN "),
      ada.sees(button("Activity")["aria-pressed"], true),
      ada.sees(button("#2 Dinner · 0 comments").count, 1),
      ada.presses(button("Words")),
      ada.sees(button("#2 Dinner · 0 comments").count, 0),
      ada.presses(button("Activity")),
      ada.fills(field("Search"), "din"),
      ada.sees(field("Search").value, "din"),
      ada.sees(button("#1 Lunch · 0 comments").count, 0),
      ada.sees(button("#2 Dinner · 0 comments").count, 1),
      ada.fills(field("Search"), ""),
      ada.sees(button("Activity")["aria-pressed"], true),
      ada.sees(button("#1 Lunch · 0 comments").count, 1),
      ada.presses(button("Words")),
      ada.sees(button("Words")["aria-pressed"], true),
    ];
  });

export const retypedSearch =
  test("Search shows its matches when the text left with Activity is typed again", (t) => {
    const ada = t.owner("Ada");
    const board = Topics({});
    return [
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Lunch", body: "Where", continuation: [] },
          { author: "Ada", title: "Dinner", body: "When", continuation: [] },
        ],
      }),
      ada.fills(field("Search"), "lun"),
      ada.presses(button("Activity")),
      ada.sees(button("#2 Dinner · 0 comments").count, 1),
      ada.fills(field("Search"), ""),
      ada.sees(field("Search").value, ""),
      ada.sees(button("Activity")["aria-pressed"], true),
      ada.fills(field("Search"), "lu"),
      ada.sees(button("#2 Dinner · 0 comments").count, 0),
      ada.fills(field("Search"), "lun"),
      ada.sees(field("Search").value, "lun"),
      ada.sees(button("Words")["aria-pressed"], true),
      ada.sees(button("#1 Lunch · 0 comments").count, 1),
      ada.sees(button("#2 Dinner · 0 comments").count, 0),
      ada.presses(button("Activity")),
      ada.sees(field("Search").value, "lun"),
      ada.sees(button("Activity")["aria-pressed"], true),
      ada.sees(button("#2 Dinner · 0 comments").count, 1),
    ];
  });
