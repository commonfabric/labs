import { test } from "@commonfabric/pattern-language/test";
import { Messages } from "./main.ts";

/** The shared extract has an audience of its own. */
export const sharing =
  test("the inbox is personal and the sheet is readable by both members", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const messages = Messages({});
    return [
      ada.sends(messages.receive, { text: "Order rye" }),
      ada.sees(messages.subject, "Subject: Order rye"),
      ben.sees(messages.subject, "Subject: "),
      ada.sends(messages.publish, { text: "Rye" }),
      ada.sees(messages.summary, "Shared: Rye"),
      ben.sees(messages.summary, "Shared: Rye"),
    ];
  });
