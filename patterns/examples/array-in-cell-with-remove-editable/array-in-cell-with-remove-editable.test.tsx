/** Follows each edit in order through the list view and the shared rows. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import EditableList from "./main.tsx";

/** Seed the two rows through the public verb so each has a real identity. */
export const groceries =
  test("appends, renames and removes a middle item", (t) => {
    const ada = t.owner("Ada");
    const list = EditableList({ title: "Groceries" });
    return [
      ada.sends(list.addItem, { detail: { message: "milk" } }),
      ada.sends(list.addItem, { detail: { message: "eggs" } }),
      ada.sees(list.name, "Groceries"),
      ada.sees(list.title, "Groceries"),
      ada.fills(control("heading", "Groceries"), ""),
      ada.sees(list.items, [{ text: "milk" }, { text: "eggs" }]),
      ada.fills(field("Message"), "bread"),
      ada.presses(button("Send")),
      ada.sees(list.items, [{ text: "milk" }, { text: "eggs" }, {
        text: "bread",
      }]),
      // Inactive fields have no change binding. Match their accessible names.
      ada.fills(field("Item 3: bread"), ""),
      ada.presses(button("Edit 1: milk")),
      ada.fills(field("Item 1: milk"), "oat milk"),
      ada.sees(list.items, [{ text: "oat milk" }, { text: "eggs" }, {
        text: "bread",
      }]),
      ada.sends(list.addItem, { detail: { message: "jam" } }),
      ada.sees(list.items, [{ text: "oat milk" }, { text: "eggs" }, {
        text: "bread",
      }, { text: "jam" }]),
      ada.fills(field("Item 4: jam"), ""),
      ada.presses(button("Remove 2: eggs")),
      ada.sees(list.items, [{ text: "oat milk" }, { text: "bread" }, {
        text: "jam",
      }]),
      ada.lacks(field("Item 2: eggs")),
      ada.fills(field("Item 2: bread"), ""),
    ];
  });

/** An edit cannot drift to the next row when another writer removes a duplicate. */
export const duplicates =
  test("edits a specific duplicate and refuses stale or unauthorized changes", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cam = t.reader("Cam");
    const list = EditableList({});
    return [
      ada.sees(list.name, "untitled"),
      ada.sees(list.items, []),
      ada.sends(list.addItem, { detail: { message: "tea" } }),
      ada.sends(list.addItem, { detail: { message: "tea" } }),
      ada.sends(list.addItem, { detail: { message: "coffee" } }),
      ada.presses(button("Edit 2: tea")),
      ben.sends(list.updateItem, { value: "other" }).refused("handler"),
      ada.fills(field("Item 2: tea"), "green tea"),
      ben.sees(list.items, [{ text: "tea" }, { text: "green tea" }, {
        text: "coffee",
      }]),
      ada.presses(button("Edit 2: green tea")),
      ben.presses(button("Remove 1: tea")),
      ada.sends(list.updateItem, { value: "stale" }).refused("handler"),
      cam.sends(list.addItem, { detail: { message: "cake" } }).refused(
        "policy",
      ),
      cam.sees(list.items, [{ text: "green tea" }, { text: "coffee" }]),
    ];
  });

/** Each writer sends their own draft. */
export const drafts = test("keeps drafts separate until Send", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const list = EditableList({});
  return [
    ada.fills(field("Message"), "red"),
    ben.fills(field("Message"), "blue"),
    ada.sees(list.items, []),
    ben.presses(button("Send")),
    ada.sees(list.items, [{ text: "blue" }]),
    ada.presses(button("Send")),
    ben.sees(list.items, [{ text: "blue" }, { text: "red" }]),
  ];
});
