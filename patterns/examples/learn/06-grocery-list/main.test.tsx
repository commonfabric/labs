/** Adds, ticks and removes rows, also when two rows look the same. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";
import GroceryList from "./main.tsx";

export const shops = test("adds, ticks and puts away", (t) => {
  const ada = t.owner("Ada");
  const list = GroceryList({ items: [{ name: "Spinach", got: false }] });
  return [
    ada.fills(field("What to buy"), " Oat milk "),
    // Pressing a message field sends its text, as the Enter key does.
    ada.presses(field("What to buy")),
    ada.sees(list.items, [
      { name: "Spinach", got: false },
      { name: "Oat milk", got: false },
    ]),
    ada.presses(control("checkbox", "Spinach")),
    ada.sees(list.left, 1),
    ada.presses(button("Put away 1 from the basket")),
    ada.sees(list.items, [{ name: "Oat milk", got: false }]),
    ada.presses(button("Remove Oat milk")),
    ada.sees(list.items, []),
  ];
});

export const twins = test("keeps two rows with the same text apart", (t) => {
  const ada = t.owner("Ada");
  const list = GroceryList({
    items: [{ name: "3 lemons", got: false }, { name: "3 lemons", got: false }],
  });
  return [
    // `read(list.items)[1]` is a reference to the second row.
    ada.sends(list.tick, ({ read }) => ({
      item: read(list.items)[1],
      got: true,
    })),
    ada.sees(list.items, [
      { name: "3 lemons", got: false },
      { name: "3 lemons", got: true },
    ]),
    ada.sends(list.remove, ({ read }) => ({ item: read(list.items)[0] })),
    ada.sees(list.items, [{ name: "3 lemons", got: true }]),
  ];
});

export const together = test("two people tick the same row", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const list = GroceryList({ items: [{ name: "Spinach", got: false }] });
  return [
    // Both pages showed an empty box when Ada and Ben pressed it.
    ada.sends(list.tick, ({ read }) => ({
      item: read(list.items)[0],
      got: true,
    })),
    ben.sends(list.tick, ({ read }) => ({
      item: read(list.items)[0],
      got: true,
    })),
    ben.sees(list.items, [{ name: "Spinach", got: true }]),
    ben.presses(control("checkbox", "Spinach")),
    ada.sees(list.items, [{ name: "Spinach", got: false }]),
  ];
});

export const startsWithRows =
  test("starts with a list and adds no blank", (t) => {
    const ada = t.owner("Ada");
    const list = GroceryList({});
    return [
      ada.sees(list.left, 4),
      ada.sends(list.add, { name: "  " }).refused("handler"),
      ada.sees(list.items, (items) => items.length === 6),
    ];
  });
