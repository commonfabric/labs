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
    ben.presses(button("🖍️ Picture")),
    ada.sees(wall.titles, ["Our kite"]),
    ada.presses(button("🧲 Poem")),
    ada.presses(button("📅 Countdown")),
    ben.sees(wall.titles, ["Our kite", "Poem", "The next big day"]),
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
    ada.presses(button("Hang it up again", wall)),
    ben.sees(wall.titles, ["Shell collection"]),
  ];
});

export const signed = test("shows the name that somebody typed", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const wall = FamilyWall({});
  return [
    ben.presses(button("🧲 Poem")),
    ada.sees(wall.hungBy, ["Hung by someone"]),
    ben.fills(field("Your name on the wall"), "Benny"),
    ben.presses(field("Your name on the wall")),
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
    ada.sees(garden.count, 2),
    ada.presses(button("Peel one off")),
    ben.sees(garden.count, 1),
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
