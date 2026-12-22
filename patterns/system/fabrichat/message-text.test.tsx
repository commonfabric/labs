/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Checks the text a message shows for its author, edits, quote and removal. */

import { control, test } from "@commonfabric/pattern-language/test";

import { MessageRow } from "./rows.tsx";

/** Each state replaces only its own part of the message. */
export const message =
  test("names the author and shows the edit, quote and tombstone", (t) => {
    const ada = t.owner("Ada");
    const own = MessageRow({
      content: {
        name: "Ada",
        own: true,
        stamp: "Today",
        edited: false,
        text: "Hello",
        live: true,
        quoted: "",
      },
    });
    const peer = MessageRow({
      content: {
        name: "Bea",
        own: false,
        stamp: "Today",
        edited: true,
        text: "Answer",
        live: true,
        quoted: "Question",
      },
    });
    const deleted = MessageRow({
      content: {
        name: "Bea",
        own: false,
        stamp: "Today",
        edited: false,
        text: "",
        live: false,
        quoted: "",
      },
    });
    return [
      ada.sees(control("strong", "", own).textContent, "You"),
      ada.sees(control("small", "", own).textContent, "Today "),
      ada.sees(control("cf-markdown", "", own).content, "Hello"),
      ada.sees(control("blockquote", "", own).count, 0),
      ada.sees(control("strong", "", peer).textContent, "Bea"),
      ada.sees(control("small", "", peer).textContent, "Today (edited)"),
      ada.sees(control("cf-markdown", "", peer).content, "Answer"),
      ada.sees(control("blockquote", "", peer).textContent, "Question"),
      ada.sees(control("em", "", peer).count, 0),
      ada.sees(control("strong", "", deleted).textContent, "Bea"),
      ada.sees(control("em", "", deleted).textContent, "Message deleted"),
      ada.sees(control("cf-markdown", "", deleted).count, 0),
    ];
  });
