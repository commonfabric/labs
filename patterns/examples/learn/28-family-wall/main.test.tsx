/**
 * Makes pieces, hangs them and takes them down. "Hang the first three" has no
 * test, because a test refuses an event that creates more than one instance.
 */

import { button, field, test } from "@commonfabric/pattern-language/test";
import FamilyWall from "./main.tsx";
import { Picture } from "./picture.tsx";
import { Poem } from "./poem.tsx";
import { Shells } from "./visitor.fixture.tsx";

export const makes = test("makes a piece with the typed name", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const wall = FamilyWall({});
  return [
    ada.sees(wall.titles, []),
    ben.fills(field("Its name"), "  Our kite "),
    ben.presses(field("Its name")),
    ada.sees(wall.titles, ["Our kite"]),
    ada.presses(button("🧲 Poem")),
    ada.fills(field("Its name"), "Soup"),
    ada.presses(field("Its name")),
    ben.sends(wall.make, { kind: "countdown", title: "Holidays" }),
    ben.sees(wall.titles, ["Our kite", "Soup", "Holidays"]),
    ben.sends(wall.make, { kind: "poem", title: " " }).refused("handler"),
    ada.lacks(button("Hang the first three")),
  ];
});

export const unknown = test("hangs a piece that it does not know", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const wall = FamilyWall({});
  const shells = Shells({});
  return [
    ben.sends(wall.hang, { piece: shells }),
    ada.sees(wall.titles, ["Shell collection"]),
    ada.sends(wall.hang, { piece: shells }).refused("handler"),
    ada.presses(button("Take down Shell collection", wall)),
    ben.sees(wall.titles, []),
    ada.presses(button("Hang Shell collection up again", wall)),
    ben.sees(wall.titles, ["Shell collection"]),
    ada.presses(button("Take down Shell collection", wall)),
    // The same piece gets its old frame back and no second one.
    ben.sends(wall.hang, { piece: shells }),
    ada.sees(wall.titles, ["Shell collection"]),
  ];
});

export const takesDown = test("hangs two pieces again", (t) => {
  const ada = t.owner("Ada");
  const wall = FamilyWall({});
  return [
    ada.sends(wall.make, { kind: "poem", title: "Soup" }),
    ada.sends(wall.make, { kind: "poem", title: "Moon" }),
    // The second of two quick presses can hit the piece that moved up.
    ada.presses(button("Take down Soup")),
    ada.presses(button("Take down Moon")),
    ada.sees(wall.titles, []),
    ada.presses(button("Hang Moon up again")),
    ada.presses(button("Hang Soup up again")),
    ada.sees(wall.titles, ["Soup", "Moon"]),
  ];
});

export const signed = test("shows the name that somebody typed", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const wall = FamilyWall({});
  return [
    ben.sends(wall.make, { kind: "poem", title: "Soup" }),
    ada.sees(wall.hungBy, ["Hung by someone"]),
    ben.sends(wall.join, { name: "Benny" }),
    ada.sees(wall.hungBy, ["Hung by Benny"]),
  ];
});

export const picture = test("puts a stamp where the person pressed", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const garden = Picture({ title: "Garden" });
  return [
    ben.presses(button("Stamp 🐈")),
    ben.presses(button("Garden. Press where the 🐈 belongs."), {
      at: [0.25, 0.75],
    }),
    // Ada still holds the tree, because each person has their own stamp.
    ada.presses(button("Garden. Press where the 🌳 belongs.")),
    ada.sees(garden.stamps, [
      { shape: "🐈", x: 0.25, y: 0.75 },
      { shape: "🌳" },
    ]),
    ada.presses(button("Peel one off")),
    ben.sees(garden.stamps, [{ shape: "🐈" }]),
  ];
});

export const moves = test("moves a stamp and keeps it on the sheet", (t) => {
  const ada = t.owner("Ada");
  const garden = Picture({ title: "Garden" });
  return [
    ada.presses(button("Move the last stamp up")),
    ada.sends(garden.stamp, { x: 7, y: 0.5 }),
    ada.sees(garden.stamps, [{ x: 1, y: 0.5 }]),
    ada.presses(button("Move the last stamp right")),
    ada.presses(button("Move the last stamp down")),
    ada.sees(garden.stamps, [{ x: 1, y: 0.55 }]),
  ];
});

export const poem = test("adds words to the poem", (t) => {
  const ada = t.owner("Ada");
  const fridge = Poem({ line: ["warm"] });
  return [
    ada.presses(button("moon")),
    ada.sees(fridge.text, "warm moon"),
    ada.presses(button("Take one off")),
    ada.sees(fridge.text, "warm"),
  ];
});
