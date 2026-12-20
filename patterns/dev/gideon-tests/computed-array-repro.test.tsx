/** Filters pending items and records which visible row was activated. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import Subject from "./computed-array-repro.tsx";

/** Each filter change replaces the active rows, including a repeated empty view. */
export const tabs = test("restores rows when leaving the done tab", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({});
  return [
    owner.sees(subject.name, "Computed Array Bug"),
    owner.sees(subject.items, []),
    owner.sees(subject.count, 0),
    owner.lacks(button("log Item 1")),
    owner.fills(control("status", "Filter: all | Total: 0"), ""),
    owner.presses(button("Add Pending Item")),
    owner.presses(button("Add Pending Item")),
    owner.sees(subject.items, [{ name: "Item 1", status: "pending" }, {
      name: "Item 2",
      status: "pending",
    }]),
    owner.sees(subject.count, 2),
    owner.fills(control("status", "Filter: all | Total: 2"), ""),
    owner.fills(button("log Item 1"), ""),
    owner.fills(control("note", "Item 1"), ""),
    owner.fills(button("log Item 2"), ""),
    owner.fills(control("note", "Item 2"), ""),
    owner.presses(control("tab", "Done")),
    owner.sees(subject.count, 0),
    owner.fills(control("status", "Filter: done | Total: 2"), ""),
    owner.lacks(button("log Item 1")),
    owner.lacks(control("note", "Item 1")),
    owner.lacks(button("log Item 2")),
    owner.lacks(control("note", "Item 2")),
    owner.presses(control("tab", "Pending")),
    owner.sees(subject.count, 2),
    owner.fills(control("status", "Filter: pending | Total: 2"), ""),
    owner.fills(button("log Item 1"), ""),
    owner.fills(control("note", "Item 1"), ""),
    owner.fills(button("log Item 2"), ""),
    owner.fills(control("note", "Item 2"), ""),
    owner.presses(control("tab", "Done")),
    owner.sees(subject.count, 0),
    owner.fills(control("status", "Filter: done | Total: 2"), ""),
    owner.lacks(button("log Item 1")),
    owner.lacks(control("note", "Item 1")),
    owner.lacks(button("log Item 2")),
    owner.lacks(control("note", "Item 2")),
    owner.presses(control("tab", "All")),
    owner.sees(subject.count, 2),
    owner.fills(control("status", "Filter: all | Total: 2"), ""),
    owner.fills(button("log Item 1"), ""),
    owner.fills(control("note", "Item 1"), ""),
    owner.fills(button("log Item 2"), ""),
    owner.fills(control("note", "Item 2"), ""),
    owner.presses(button("log Item 1")),
    owner.sees(subject.lastLog, "Item 1"),
    owner.sees(subject.items, [{ name: "Item 1" }, { name: "Item 2" }]),
    owner.sees(subject.count, 2),
    owner.fills(button("log Item 1"), ""),
    owner.fills(button("log Item 2"), ""),
  ];
});
