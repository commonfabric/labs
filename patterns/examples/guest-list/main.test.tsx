/** Exercises row identity with two counters that start out identical. */

import { button, test } from "@commonfabric/pattern-language/test";

import GuestList from "./main.tsx";

/** Each tab selects its own row and sees the other tab's edits. */
export const selection = test("keeps selections local to each tab", (t) => {
  const owner = t.owner("Ada");
  const tab = owner.session("Other tab");
  const reader = t.reader("Ben");
  const app = GuestList({});
  return [
    owner.presses(button("Add plum")),
    tab.sends(app.add, { label: "Plum" }),
    owner.sends(app.select, ({ read }) => ({ item: read(app.items)[0] })),
    tab.sees(app.selected, undefined),
    tab.sends(app.select, ({ read }) => ({ item: read(app.items)[1] })),
    owner.sends(app.bump, ({ read }) => ({ item: read(app.items)[0] })),
    owner.sees(app.selected, { count: 1 }),
    tab.sees(app.selected, { count: 0 }),
    reader.sees(app.items, [{ count: 1 }, { count: 0 }]),
    reader.sends(app.bump, ({ read }) => ({ item: read(app.items)[0] }))
      .refused("policy"),
    tab.sends(app.remove, ({ read }) => ({ item: read(app.items)[0] })),
    owner.sees(app.selected, undefined),
    tab.sees(app.selected, { count: 0 }),
    owner.sees(app.items, [{ count: 0 }]),
  ];
});
