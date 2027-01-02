/**
 * Packs, unpacks and folds boxes. A test cannot press a control inside a part,
 * so it sends the events that the box sends.
 */

import { button, field, test } from "@commonfabric/pattern-language/test";
import MovingBoxes from "./main.tsx";

export const packs = test("puts each thing into its own box", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const move = MovingBoxes({ boxes: [], things: [] });
  return [
    ada.fills(field("Room of the next box"), " Kitchen "),
    ada.presses(field("Room of the next box")),
    ben.fills(field("Room of the next box"), "Study"),
    ben.presses(field("Room of the next box")),
    ada.sends(move.put, ({ read }) => ({
      box: read(move.boxes)[0],
      name: "Kettle",
    })),
    ben.sends(move.put, ({ read }) => ({
      box: read(move.boxes)[1],
      name: "Desk lamp",
    })),
    ben.sends(move.put, ({ read }) => ({
      box: read(move.boxes)[0],
      name: "Mugs",
    })),
    ada.sees(move.boxes, [
      { number: 1, room: "Kitchen" },
      { number: 2, room: "Study" },
    ]),
    ada.sees(move.things, [
      { name: "Kettle", box: 1 },
      { name: "Desk lamp", box: 2 },
      { name: "Mugs", box: 1 },
    ]),
    ada.sends(move.takeOut, ({ read }) => ({ thing: read(move.things)[0] })),
    ada.sees(move.things, [{ name: "Desk lamp" }, { name: "Mugs" }]),
  ];
});

export const folds = test("folds only an empty box", (t) => {
  const ada = t.owner("Ada");
  const move = MovingBoxes({
    boxes: [
      { number: 1, room: "Kitchen" },
      { number: 2, room: "Study" },
      { number: 3, room: "Bedroom" },
    ],
    things: [{ name: "Kettle", box: 1 }],
  });
  return [
    ada.sends(move.fold, ({ read }) => ({ box: read(move.boxes)[0] }))
      .refused("handler"),
    ada.sends(move.fold, ({ read }) => ({ box: read(move.boxes)[1] })),
    ada.sees(move.boxes, [{ number: 1 }, { number: 3 }]),
    ada.sends(move.addBox, { room: " " }).refused("handler"),
    ada.sends(move.addBox, { room: "Hall" }),
    // Two boxes with the number 3 would show the same things.
    ada.sees(move.boxes, [
      { number: 1 },
      { number: 3 },
      { number: 4, room: "Hall" },
    ]),
  ];
});

/** The second of two quick presses hits what moves up to the same place. */
export const undoes = test("brings back what went last", (t) => {
  const ada = t.owner("Ada");
  const move = MovingBoxes({
    boxes: [
      { number: 1, room: "Kitchen" },
      { number: 2, room: "Study" },
      { number: 3, room: "Bedroom" },
    ],
    things: [{ name: "Kettle", box: 1 }, { name: "Mugs", box: 1 }],
  });
  return [
    ada.lacks(button("Undo")),
    ada.sends(move.takeOut, ({ read }) => ({ thing: read(move.things)[0] })),
    ada.sends(move.takeOut, ({ read }) => ({ thing: read(move.things)[0] })),
    ada.presses(button("Undo")),
    ada.sees(move.things, [{ name: "Mugs", box: 1 }]),
    ada.lacks(button("Undo")),
    ada.sends(move.fold, ({ read }) => ({ box: read(move.boxes)[1] })),
    ada.sends(move.fold, ({ read }) => ({ box: read(move.boxes)[1] })),
    ada.presses(button("Undo")),
    ada.sees(move.boxes, [{ number: 1 }, { number: 3, room: "Bedroom" }]),
    // A new box can get the number of the one that was folded.
    ada.sends(move.fold, ({ read }) => ({ box: read(move.boxes)[1] })),
    ada.sends(move.addBox, { room: "Hall" }),
    ada.lacks(button("Undo")),
    ada.sees(move.boxes, [{ number: 1 }, { number: 2, room: "Hall" }]),
  ];
});

export const reads = test("a reader looks and changes nothing", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const move = MovingBoxes({});
  return [
    ada.sends(move.addBox, { room: "Bath" }),
    cleo.sees(move.boxes, (boxes) => boxes.length === 5),
    cleo.lacks(field("Room of the next box")),
    cleo.sends(move.addBox, { room: "Attic" }).refused("role"),
  ];
});

export const strange = test("puts nothing without a name into a box", (t) => {
  const ada = t.owner("Ada");
  const move = MovingBoxes({});
  return [
    ada.sends(move.put, ({ read }) => ({
      box: read(move.boxes)[0],
      name: "  ",
    })).refused("handler"),
  ];
});
