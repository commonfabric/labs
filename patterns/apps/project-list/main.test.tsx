/** Tests the rendered project controls and access to the shared list. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import ProjectList from "./main.tsx";

/** A removed project leaves the numbered addition in the same list. */
export const controls = test("adds and removes the addressed project", (t) => {
  const owner = t.owner("Ada");
  const writer = t.writer("Ben");
  const reader = t.reader("Cam");
  const app = ProjectList({});
  return [
    owner.sees(app.name, "Project List"),
    owner.sends(app.add, { title: "Second" }),
    writer.presses(button("+ Label")),
    reader.sees(app.titles, ["Second", "Project 2"]),
    reader.sees(app.completed, [false, false]),
    owner.presses(control("checkbox", "Complete Project 2")),
    reader.sees(app.completed, [false, true]),
    writer.presses(control("checkbox", "Reopen Project 2")),
    reader.sees(app.completed, [false, false]),
    owner.presses(button("Remove Second")),
    reader.sees(app.titles, ["Project 2"]),
    reader.lacks(button("Remove Second")),
    owner.presses(control("checkbox", "Complete Project 2")),
    reader.sees(app.completed, [true]),
    writer.presses(control("checkbox", "Reopen Project 2")),
    reader.sees(app.completed, [false]),
    reader.sends(app.add, {}).refused("policy"),
    reader.sends(app.toggle, ({ read }) => ({ item: read(app.items)[0] }))
      .refused("policy"),
    reader.sends(app.toggleItem, { index: 0 }).refused("policy"),
    owner.sees(app.completed, [false]),
    owner.sees(app.titles, ["Project 2"]),
  ];
});

/** All add controls number by current length, even after a removal. */
export const numbering =
  test("acts on the selected row among duplicate labels", (t) => {
    const owner = t.owner("Ada");
    const writer = t.writer("Ben");
    const reader = t.reader("Cam");
    const app = ProjectList({});
    return [
      writer.presses(button("Add second label")),
      writer.presses(button("Add third label")),
      owner.sees(app.titles, ["Project 1", "Project 2"]),
      writer.sends(app.toggle, ({ read }) => ({ item: read(app.items)[1] })),
      reader.sees(app.completed, [false, true]),
      reader.sends(app.remove, ({ read }) => ({ item: read(app.items)[0] }))
        .refused("policy"),
      owner.sends(app.remove, ({ read }) => ({ item: read(app.items)[0] })),
      owner.sends(app.add, {}),
      writer.sees(app.titles, ["Project 2", "Project 2"]),
      reader.sees(app.completed, [true, false]),
      owner.sends(app.toggleItem, { index: 5 }),
      owner.sends(app.toggleItem, { index: -1 }),
      reader.sees(app.completed, [true, false]),
      writer.sends(app.remove, ({ read }) => ({ item: read(app.items)[1] })),
      reader.sees(app.titles, ["Project 2"]),
      reader.sees(app.completed, [true]),
    ];
  });
