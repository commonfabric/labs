/** Walks through the rooms, looks for receipts, and moves and removes things. */

import { button, field, test } from "@commonfabric/pattern-language/test";
import HomeInventory from "./main.tsx";

export const rooms = test("lists one room, or what lacks a receipt", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = HomeInventory({
    things: [
      { name: "Sofa", room: "Living room", worth: 900, receipt: "Folder" },
      { name: "Pots", room: "Kitchen", worth: 200, receipt: "" },
      { name: "Oven", room: "Kitchen", worth: 700, receipt: "Mail" },
    ],
  });
  return [
    ada.sees(home.total, 1800),
    ada.presses(button("Kitchen: 2 things")),
    ada.sees(home.shown, ["Pots", "Oven"]),
    // Each tab looks at a room of its own.
    ben.sees(home.shown, ["Sofa"]),
    ada.presses(button("1 without a receipt")),
    ada.sees(home.shown, ["Pots"]),
    ada.presses(button("Change Pots")),
    ada.fills(field("Where the receipt is"), " Drawer "),
    ben.sees(home.missing, 0),
    // The thing stays until Ada is done with it.
    ada.sees(home.shown, ["Pots"]),
    ada.presses(button("Done")),
    ada.sees(home.shown, []),
  ];
});

export const changes = test("adds, changes, carries and removes", (t) => {
  const ada = t.owner("Ada");
  const home = HomeInventory({ things: [] });
  return [
    ada.presses(button("Cellar: Empty")),
    ada.fills(field("Something else in this room"), " Skis "),
    ada.presses(field("Something else in this room")),
    ada.fills(field("Worth in dollars"), "340"),
    ada.fills(field("What it is"), "Two pairs of skis"),
    ada.presses(button("Carry to: Hall")),
    ada.sees(home.things, [
      { name: "Two pairs of skis", room: "Hall", worth: 340, receipt: "" },
    ]),
    ada.presses(button("Done")),
    ada.presses(button("Hall: 1 thing")),
    ada.presses(button("Change Two pairs of skis")),
    ada.presses(button("Remove")),
    ada.presses(button("Keep it")),
    ada.presses(button("Remove")),
    ada.presses(button("Yes, remove it")),
    ada.sees(home.things, []),
  ];
});

export const refuses = test("refuses a blank name and odd amounts", (t) => {
  const ada = t.owner("Ada");
  const home = HomeInventory({
    things: [{ name: "Oven", room: "Kitchen", worth: 700, receipt: "" }],
  });
  return [
    ada.sends(home.add, { name: "  ", room: "Hall" }).refused("handler"),
    ada.sends(home.setWorth, ({ read }) => ({
      thing: read(home.things)[0],
      worth: "-5",
    })).refused("handler"),
    ada.sends(home.setWorth, ({ read }) => ({
      thing: read(home.things)[0],
      worth: "12.50",
    })).refused("handler"),
    ada.sends(home.setWorth, ({ read }) => ({
      thing: read(home.things)[0],
      worth: "",
    })).refused("handler"),
    ada.sends(home.setWorth, ({ read }) => ({
      thing: read(home.things)[0],
      worth: "10000001",
    })).refused("handler"),
    ada.sends(home.rename, ({ read }) => ({
      thing: read(home.things)[0],
      name: "  ",
    })).refused("handler"),
    ada.sees(home.things, [{ name: "Oven", worth: 700 }]),
  ];
});
