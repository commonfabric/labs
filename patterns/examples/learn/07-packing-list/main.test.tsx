/** Packs things into bags, leaves one at home and unpacks for the way home. */

import {
  button,
  control,
  field,
  including,
  test,
} from "@commonfabric/pattern-language/test";
import PackingList from "./main.tsx";

export const packs = test("adds a thing to the open bag", (t) => {
  const ada = t.owner("Ada");
  const list = PackingList({
    things: [{ name: "Passport", bag: "Carry-on", packed: false }],
  });
  return [
    ada.presses(button("Day pack: Empty")),
    ada.fills(field("One more thing"), "Water bottle"),
    ada.presses(field("One more thing")),
    ada.sees(list.things, [
      { name: "Passport", bag: "Carry-on", packed: false },
      { name: "Water bottle", bag: "Day pack", packed: false },
    ]),
    ada.presses(control("checkbox", "Water bottle")),
    ada.sees(list.packed, 1),
    // The page shows the things of one bag only.
    ada.lacks(control("checkbox", "Passport")),
    ada.presses(button("Carry-on: 0 of 1")),
    ada.lacks(button("Leave Passport at home")),
    ada.presses(button("Leave something at home")),
    ada.presses(button("Leave Passport at home")),
    ada.sees(list.things, [{ name: "Water bottle", packed: true }]),
  ];
});

export const oneAtATime = test("leaves one thing at a time", (t) => {
  const ada = t.owner("Ada");
  const list = PackingList({
    things: [
      { name: "Linen shirts", bag: "Suitcase", packed: true },
      { name: "Light sweater", bag: "Suitcase", packed: false },
    ],
  });
  return [
    ada.presses(button("Leave something at home")),
    ada.presses(button("Leave Linen shirts at home")),
    // The sweater is now where the shirts were, and it has no button.
    ada.lacks(button("Leave Light sweater at home")),
    ada.sees(list.things, [{ name: "Light sweater" }]),
  ];
});

export const together = test("two people pack the same thing", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const list = PackingList({
    things: [{ name: "Passport", bag: "Carry-on", packed: false }],
  });
  return [
    // Both pages showed an empty box when Ada and Ben pressed it.
    ada.sends(list.pack, ({ read }) => ({
      thing: read(list.things)[0],
      packed: true,
    })),
    ben.sends(list.pack, ({ read }) => ({
      thing: read(list.things)[0],
      packed: true,
    })),
    ben.sees(list.packed, 1),
  ];
});

export const wayHome = test("unpacks every bag at once", (t) => {
  const ada = t.owner("Ada");
  const list = PackingList({});
  return [
    ada.sees(list.packed, 3),
    ada.presses(button("Unpack everything for the way home")),
    ada.sees(list.packed, 0),
    ada.sees(list.things, including([{ name: "Passport", packed: false }])),
    ada.lacks(button("Unpack everything for the way home")),
  ];
});

export const blank = test("refuses a thing without a name", (t) => {
  const ada = t.owner("Ada");
  const list = PackingList({ things: [] });
  return [
    ada.sends(list.add, { name: " ", bag: "Suitcase" }).refused("handler"),
    ada.sees(list.things, []),
  ];
});
