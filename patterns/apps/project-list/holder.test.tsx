/** Tests the identity of a project across changes to its completion. */

import { test } from "@commonfabric/pattern-language/test";

import Holder from "./holder.tsx";

/** The original reference follows both writes and still identifies the row. */
export const identity = test("keeps a selected project across toggles", (t) => {
  const owner = t.owner("Ada");
  const writer = t.writer("Ben");
  const app = Holder({});
  return [
    owner.sends(app.seed, { title: "First" }),
    owner.sends(app.seed, { title: "Second" }),
    owner.sees(app.titles, ["First", "Second"]),
    owner.sends(app.selectFirst, undefined),
    owner.sees(app.heldTitle, "First"),
    writer.sees(app.matches, false),
    owner.sees(app.matches, true),
    owner.sends(app.toggle, { index: 0 }),
    owner.sees(app.completed, [true, false]),
    owner.sees(app.matches, true),
    owner.sees(app.heldDone, true),
    owner.sends(app.toggle, { index: 0 }),
    owner.sees(app.completed, [false, false]),
    owner.sees(app.matches, true),
    owner.sees(app.heldDone, false),
    owner.sends(app.toggleRow, ({ read }) => ({ item: read(app.items)[0] })),
    owner.sees(app.matches, true),
    owner.sees(app.heldDone, true),
    owner.sees(app.completed, [true, false]),
    owner.sends(app.toggleRow, ({ read }) => ({ item: read(app.items)[0] })),
    owner.sees(app.matches, true),
    owner.sees(app.heldDone, false),
    owner.sends(app.removeSelected, undefined),
    owner.sees(app.titles, ["Second"]),
    owner.sends(app.toggle, { index: 5 }),
    owner.sees(app.titles, ["Second"]),
    owner.sees(app.completed, [false]),
  ];
});
