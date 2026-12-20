/** Checks which profile badges reach the active template. */

import { control, test } from "@commonfabric/pattern-language/test";

import { MessageRow } from "./rows.tsx";

/** The avatar uses the display name even on the viewer's own messages. */
export const byline =
  test("shows named badges and omits an empty byline", (t) => {
    const a = t.owner("Ada");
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
        name: "Ben",
        own: false,
        stamp: "Today",
        edited: false,
        text: "Hi",
        live: true,
        quoted: "",
      },
    });
    const removed = MessageRow({
      content: {
        name: "",
        own: false,
        stamp: "Today",
        edited: false,
        text: "",
        live: false,
        quoted: "",
      },
    });
    return [
      a.fills(control("img", "Ada", own), ""),
      a.fills(control("img", "Ben", peer), ""),
      a.lacks(control("img", "", removed)),
      a.lacks(control("img", "Ben", removed)),
    ];
  });
