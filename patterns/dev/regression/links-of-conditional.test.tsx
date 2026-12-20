/** Tests the truthiness and value of badge fields through row references. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./links-of-conditional.tsx";

/** An empty badge remains falsy even when its row is present. */
export const badges = test("reads through a copy of the row list", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({
    rows: [{ title: "Row 0", badge: "" }, { title: "Row 1", badge: "#1" }],
  });
  return [
    owner.sees(subject.hasBadge, ["no", "yes"]),
    owner.sees(subject.badges, ["", "#1"]),
  ];
});
