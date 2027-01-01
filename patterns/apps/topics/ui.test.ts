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

/** The text is gone from the form, so a later press has nothing to add. */
export const emptied =
  test("Filing, commenting and linking empty the fields they took", (t) => {
    const ada = t.owner("Ada");
    const board = Topics({});
    return [
      ada.fills(field("Title", board), "Lunch"),
      ada.fills(field("Body", board), "Where"),
      ada.sends(board.file, {
        rows: [{
          author: "Ada",
          title: "Lunch",
          body: "Where",
          continuation: [],
        }],
      }),
      ada.sees(field("Title", board).value, ""),
      ada.sees(field("Body", board).value, ""),
      ada.presses(button("File Topic", board)).refused("handler"),
      ada.sees(board.topics, [{ title: "Lunch", number: 1 }]),
      ada.sends(board.selectTopic, { number: 1 }),
      ada.fills(field("Comment", board), "Noon"),
      ada.fills(field("Link URL", board), "https://example.com/menu"),
      ada.sends(board.comment, ({ read }) => ({
        rows: [{
          author: "Ada",
          continuation: [],
          removed: false,
          text: "Noon",
          topic: read(board.activity)[0].address,
        }],
      })),
      ada.sees(field("Comment", board).value, ""),
      ada.sees(field("Link URL", board).value, "https://example.com/menu"),
      ada.presses(button("Post Comment", board)).refused("handler"),
      ada.sends(board.link, ({ read }) => ({
        rows: [{
          author: "Ada",
          caption: "",
          kind: "web",
          removed: false,
          topic: read(board.activity)[0].address,
          url: "https://example.com/menu",
        }],
      })),
      ada.sees(field("Link URL", board).value, ""),
      ada.presses(button("Add link", board)).refused("handler"),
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

/** A nickname can match another person's name. */
export const bylines =
  test("the filing, edits and replies name their own writers", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const board = Topics({});
    return [
      ben.fills(field("Display name"), "Ada"),
      ben.fills(field("Title"), "Lunch"),
      ben.fills(field("Body"), "Where?"),
      ben.presses(button("File Topic")),
      ada.sends(board.selectTopic, { number: 1 }),
      ben.sends(board.selectTopic, { number: 1 }),
      ada.sees(board.topics, [{ author: "Ada" }]),
      ada.sees(control("note", "Nickname").textContent, "Nickname: Ada"),
      ben.sees(control("note", "Filed by").textContent, "You"),
      ada.sees(
        control("note", "Filed by").textContent,
        (name) =>
          name !== "Ada" && name !== "You" && name !== "Unknown author" &&
          name !== "Multiple authors" && name !== "",
      ),
      ada.fills(field("Title"), "Dinner"),
      ada.presses(button("Update title")),
      ada.sees(control("note", "Title edited by").textContent, "You"),
      ada.fills(field("Body"), "When?"),
      ada.presses(button("Update body")),
      ada.sees(control("note", "Body edited by").textContent, "You"),
      ben.sees(
        control("note", "Body edited by").textContent,
        (name) =>
          name !== "Ada" && name !== "You" && name !== "Unknown author" &&
          name !== "Multiple authors" && name !== "",
      ),
      ben.sees(control("note", "Filed by").textContent, "You"),
      ben.fills(field("Comment"), "Noon"),
      ben.presses(button("Post Comment")),
      ben.sees(control("note", "Comment posted by").textContent, "You"),
      ada.sees(
        control("note", "Comment posted by").textContent,
        (name) =>
          name !== "Ada" && name !== "You" && name !== "Unknown author" &&
          name !== "Multiple authors" && name !== "",
      ),
      ben.fills(field("Link URL"), "https://example.com/menu"),
      ben.presses(button("Add link")),
      ben.sees(control("note", "Link posted by").textContent, "You"),
      ada.sees(
        control("note", "Link posted by").textContent,
        (name) =>
          name !== "Ada" && name !== "You" && name !== "Unknown author" &&
          name !== "Multiple authors" && name !== "",
      ),
      ben.presses(button("Retract link")),
      ben.presses(button("Retract comment")),
      ben.sees(control("note", "Link retracted by").textContent, "You"),
      ben.sees(control("note", "Comment retracted by").textContent, "You"),
    ];
  });
