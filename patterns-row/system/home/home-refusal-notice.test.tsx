/** Checks Home controls with a refusal supplied by the inbox adapter. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import { Home } from "./main.tsx";

/** The owner's tabs stay private when Home receives a stranger's refusal. */
export const privateHome =
  test("keeps visitors out of Home with a refused inbox", (t) => {
    const owner = t.owner("Owner");
    const visitor = t.writer("Visitor");
    const reader = t.reader("Reader");
    const home = Home({
      owner,
      directory: [{ label: "Home" }],
      refusals: [{
        code: "inbox-adoption-acl-mismatch",
        noticed: "2026-10-09 12:00 UTC",
        own: false,
      }],
    });
    return [
      owner.presses(control("tab", "Profile", home)),
      visitor.lacks(control("tab", "Profile", home)),
      reader.lacks(control("tab", "Profile", home)),
      visitor.lacks(button("Create profile", home)),
      reader.lacks(button("Create profile", home)),
      owner.presses(control("tab", "Spaces", home)),
      visitor.lacks(control("tab", "Spaces", home)),
      reader.lacks(control("tab", "Spaces", home)),
    ];
  });
