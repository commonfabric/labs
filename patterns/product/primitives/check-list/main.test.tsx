/** Verifies shared rows, live references and the rendered checklist. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import BoundCheckList from "./bound.tsx";
import CheckList from "./main.tsx";

/** The edit selection holds the same row across every toggle. */
export const held =
  test("keeps a reference through completion and clearing", (t) => {
    const a = t.owner("Ada");
    const list = CheckList({});
    return [
      a.sees(list.titles, []),
      a.sees(list.remainingCount, 0),
      a.sends(list.addItem, { title: "Passport" }),
      a.sends(list.addItem, { title: "Socks", quantity: 6 }),
      a.sees(list.titles, ["Passport", "Socks"]),
      a.sees(list.remainingCount, 2),
      a.sees(list.completedCount, 0),
      a.sees(list.quantities, [1, 6]),
      a.sends(list.addItem, { title: "   " }),
      a.sees(list.titles, ["Passport", "Socks"]),
      a.presses(button("Edit 1: Passport")),
      a.sends(list.toggleItem, ({ read }) => ({ item: read(list.editing)[0] })),
      a.sees(list.completed, [true, false]),
      a.sees(list.remainingCount, 1),
      a.sees(list.completedCount, 1),
      a.sees(list.summary, "done: Passport, open: Socks"),
      a.sends(list.toggleItem, ({ read }) => ({ item: read(list.editing)[0] })),
      a.sees(list.completed, [false, false]),
      a.sends(list.toggleItem, ({ read }) => ({ item: read(list.editing)[0] })),
      a.sees(list.completedCount, 1),
      a.sends(list.clearCompleted, undefined),
      a.sees(list.titles, ["Socks"]),
      a.presses(button("Edit 1: Socks")),
      a.sends(list.removeItem, ({ read }) => ({ item: read(list.editing)[0] })),
      a.sees(list.titles, []),
      a.sends(list.addItem, { title: "Boots" }),
      // An empty fill matches the visible status text without sending an event.
      a.fills(control("status", "1 left, 0 done"), ""),
      a.sees(list.name, "Checklist (1 left)"),
      a.presses(button("Remove 1: Boots")),
      a.sees(list.titles, []),
      a.presses(button("Add")),
      a.sees(list.titles, []),
    ];
  });

/** Both the row button and the public verb write through the supplied collection. */
export const seeded =
  test("removes seeded rows through controls and references", (t) => {
    const a = t.owner("Ada");
    const seeded = BoundCheckList({
      items: [{ title: "Set table", done: false, quantity: 1 }, {
        title: "Buy bread",
        done: false,
        quantity: 1,
      }],
    });
    const external = BoundCheckList({
      items: [{ title: "Passport", done: false, quantity: 1 }, {
        title: "Tickets",
        done: false,
        quantity: 1,
      }],
    });
    return [
      a.sees(seeded.titles, ["Set table", "Buy bread"]),
      a.presses(button("Remove 1: Set table", seeded)),
      a.sees(seeded.titles, ["Buy bread"]),
      a.sees(seeded.remainingCount, 1),
      a.sends(
        external.removeItem,
        ({ read }) => ({ item: read(external.items)[0] }),
      ),
      a.sees(external.titles, ["Tickets"]),
    ];
  });

/** Writers have separate drafts and edit the chosen duplicate by reference. */
export const edits =
  test("shares item edits and keeps drafts in their session", (t) => {
    const a = t.owner("Ada");
    const b = a.session("Work");
    const w = t.writer("Ben");
    const r = t.reader("Cam");
    const list = CheckList({ showQuantity: true });
    return [
      a.fills(field("New item"), "  Hat  "),
      b.presses(button("Add")),
      w.sees(list.titles, []),
      a.presses(button("Add")),
      a.presses(button("Add")),
      w.sees(list.titles, ["Hat"]),
      w.sends(list.addItem, { title: "Hat" }),
      a.presses(button("Edit 2: Hat")),
      w.presses(button("Remove 1: Hat")),
      a.fills(field("Title of Hat"), "Boots"),
      a.fills(field("Quantity of Boots"), "2"),
      r.sees(list.titles, ["Boots"]),
      r.sees(list.quantities, [2]),
      w.presses(control("checkbox", "Toggle 1: Boots")),
      r.sees(list.completed, [true]),
      r.sends(list.clearCompleted, undefined).refused("policy"),
      r.sends(list.addItem, { title: "Other" }).refused("policy"),
      r.sends(list.toggleItem, ({ read }) => ({ item: read(list.items)[0] }))
        .refused("policy"),
      r.sends(list.removeItem, ({ read }) => ({ item: read(list.items)[0] }))
        .refused("policy"),
      a.sees(list.summary, "done: Boots"),
      w.presses(button("Clear completed")),
      r.sees(list.titles, []),
      w.lacks(button("Clear completed")),
    ];
  });
