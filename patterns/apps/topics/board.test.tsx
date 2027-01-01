/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Files, finds and discusses topics through the board's rendered controls. */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import { Topics } from "./ui.tsx";

/** Only a filing that succeeds changes the list. Ada's drafts stay. */
export const filing =
  test("files a topic from its drafts once it has a title and a name", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const eve = t.stranger("Eve");
    const board = Topics({});
    return [
      ben.sees(control("strong", "", board).textContent, "0 filed"),
      ben.sees(control("li", "", board).count, 0),
      ada.presses(button("File Topic", board)).refused("handler"),
      ada.fills(field("Display name", board), "  "),
      ada.fills(field("Title", board), " Alpha "),
      ada.fills(field("Body", board), "    garden notes\nline two\n"),
      ada.presses(button("File Topic", board)).refused("handler"),
      eve.sends(board.file, {
        rows: [{ author: "Eve", title: "Plum", body: "", continuation: [] }],
      }).refused("not-found"),
      ben.sees(control("strong", "", board).textContent, "0 filed"),
      ben.sees(control("li", "", board).count, 0),
      ada.sees(field("Title", board).value, " Alpha "),
      ada.sees(field("Body", board).value, "    garden notes\nline two\n"),
      ada.fills(field("Display name", board), "Ada"),
      ada.presses(button("File Topic", board)),
      ben.sees(control("li", "", board).all.textContent, [
        "#1 Alpha · 0 comments",
      ]),
    ];
  });

/** A second member opens the filed topic from its card. */
export const reading =
  test("opens a filed topic with its author and exact body", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const board = Topics({});
    return [
      ada.sends(board.file, {
        rows: [{
          author: " Ada ",
          title: " Alpha ",
          body: "    garden notes\nline two\n",
          continuation: [],
        }],
      }),
      ben.sees(control("li", "", board).all.textContent, [
        "#1 Alpha · 0 comments",
      ]),
      ben.sees(
        control("p", "", board).textContent,
        "Select a topic to read the discussion.",
      ),
      ben.presses(button("#1 Alpha · 0 comments", board)),
      ben.sees(control("h2", "", board).textContent, "#1 Alpha"),
      ben.sees(control("strong", "", board).textContent, "1 filed"),
      ben.sees(control("note", "Nickname", board).textContent, "Nickname: Ada"),
      ben.sees(
        control("p", "", board).textContent,
        "    garden notes\nline two\n",
      ),
      ben.lacks(control("note", "Body edited by", board)),
      ben.lacks(control("note", "Title edited by", board)),
      ada.sees(control("h2", "", board).count, 0),
    ];
  });

/** The issuer accompanies each display name, and drafts stay in one session. */
export const authors =
  test("attributes topics to their issuers and keeps drafts private", (t) => {
    const ada = t.owner("Ada");
    const tab = ada.session("Second tab");
    const ben = t.writer("Ben");
    const board = Topics({});
    return [
      ada.fills(field("Display name", board), "Alex"),
      tab.sees(field("Display name", board).value, "Guest"),
      ben.sees(field("Display name", board).value, "Guest"),
      ada.sends(board.file, {
        rows: [{ author: "Alex", title: "Alpha", body: "", continuation: [] }],
      }),
      ada.fills(field("Title", board), "Draft"),
      tab.sees(field("Title", board).value, ""),
      ben.sees(field("Title", board).value, ""),
      wait({ seconds: 2 }),
      ben.sends(board.file, {
        rows: [{ author: "Alex", title: "Beta", body: "", continuation: [] }],
      }),
      ada.sees(board.topics, [
        { author: "Alex", number: 1, title: "Alpha" },
        { author: "Alex", number: 2, title: "Beta" },
      ]),
      ada.sees(board.topics, (rows) => rows[0].issuer !== rows[1].issuer),
      ada.sees(control("li", "", board).all.textContent, [
        "#2 Beta · 0 comments",
        "#1 Alpha · 0 comments",
      ]),
      ada.sees(board.activity, [{ number: 2 }, { number: 1 }]),
      ada.sees(field("Title", board).value, "Draft"),
    ];
  });

/** Selecting a topic opens empty editors and offers the other topics. */
export const selection =
  test("clears the reply drafts when another topic opens", (t) => {
    const ada = t.owner("Ada");
    const board = Topics({});
    return [
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Alpha", body: "One", continuation: [] },
          { author: "Ada", title: "Beta", body: "Two", continuation: [] },
        ],
      }),
      ada.presses(button("#1 Alpha · 0 comments", board)),
      ada.sees(button("Mention #2 Beta", board).count, 1),
      ada.lacks(button("Mention #1 Alpha", board)),
      ada.fills(field("Comment", board), "   "),
      ada.presses(button("Post Comment", board)).refused("handler"),
      ada.sees(field("Comment", board).value, "   "),
      ada.fills(field("Link URL", board), "file:///local"),
      ada.presses(button("Add link", board)).refused("handler"),
      ada.sees(field("Link URL", board).value, "file:///local"),
      ada.sees(control("code", "", board).count, 0),
      ada.sees(button("#1 Alpha · 0 comments", board).count, 1),
      ada.presses(button("#2 Beta · 0 comments", board)),
      ada.sees(control("p", "", board).textContent, "Two"),
      ada.sees(field("Comment", board).value, ""),
      ada.sees(field("Link URL", board).value, ""),
    ];
  });

/** The number of cards follows the reader to another session. */
export const pages =
  test("shows fifty cards at a time and counts every topic", (t) => {
    const ada = t.owner("Ada");
    const tab = ada.session("Second tab");
    const ben = t.reader("Ben");
    const board = Topics({});
    return [
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
        ],
      }),
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
        ],
      }),
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
        ],
      }),
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
        ],
      }),
      ada.sends(board.file, {
        rows: [
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
          { author: "Ada", title: "Card", body: "", continuation: [] },
        ],
      }),
      ada.lacks(button("Show More (+50)", board)),
      ada.sees(control("li", "", board).count, 50),
      ada.sends(board.file, {
        rows: [{ author: "Ada", title: "Extra", body: "", continuation: [] }],
      }),
      ada.sees(control("strong", "", board).textContent, "51 filed"),
      ada.sees(control("li", "", board).count, 50),
      ada.lacks(button("Show Fewer (-50)", board)),
      ada.presses(button("Show More (+50)", board)),
      ada.sees(control("li", "", board).count, 51),
      tab.sees(control("li", "", board).count, 51),
      ada.lacks(button("Show More (+50)", board)),
      ben.sees(control("li", "", board).count, 50),
      ada.presses(button("Show Fewer (-50)", board)),
      ada.sees(control("li", "", board).count, 50),
      ada.lacks(button("Show Fewer (-50)", board)),
    ];
  });

/** The search belongs to one session and matches word prefixes. */
export const search =
  test("filters one session's cards by title and body prefixes", (t) => {
    const ada = t.owner("Ada");
    const tab = ada.session("Second tab");
    const board = Topics({});
    return [
      ada.sends(board.file, {
        rows: [
          {
            author: "Ada",
            title: "Alpha",
            body: "garden notes",
            continuation: [],
          },
          {
            author: "Ada",
            title: "New beta",
            body: "Blue sky",
            continuation: [],
          },
          { author: "Ada", title: "Gamma", body: "", continuation: [] },
        ],
      }),
      ada.presses(button("Words", board)),
      ada.fills(field("Search", board), "  GaRD  "),
      ada.sees(control("li", "", board).all.textContent, [
        "#1 Alpha · 0 comments",
      ]),
      ada.fills(field("Search", board), "new BE"),
      ada.sees(control("li", "", board).all.textContent, [
        "#2 New beta · 0 comments",
      ]),
      ada.fills(field("Search", board), "blue garden"),
      ada.sees(control("li", "", board).count, 0),
      tab.sees(control("li", "", board).count, 3),
      ada.fills(field("Search", board), "   "),
      ada.sees(control("li", "", board).count, 3),
      ada.fills(field("Search", board), "garden"),
      ada.sees(control("li", "", board).count, 1),
      ada.presses(button("Activity", board)),
      ada.sees(control("li", "", board).count, 3),
    ];
  });
