/** Writes signs, hangs them up and takes them down. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";
import DoorSign from "./main.tsx";

export const hangs = test("hangs up what was written", (t) => {
  const ada = t.owner("Ada");
  const door = DoorSign({});
  return [
    ada.lacks(button("Hang it up")),
    ada.fills(field("Next sign"), "  Gone to the bakery "),
    ada.sees(door.sign, "Baby asleep. Please knock softly."),
    ada.presses(button("Hang it up")),
    ada.sees(door.sign, "Gone to the bakery"),
    // In a browser, the same press also submits the form.
    ada.presses(control("form", "New sign")),
    ada.lacks(button("Hang it up")),
  ];
});

export const pressedTwice = test("hangs up once after two presses", (t) => {
  const ada = t.owner("Ada");
  const door = DoorSign({});
  return [
    ada.fills(field("Next sign"), "In the garden"),
    ada.presses(button("Hang it up")),
    ada.presses(button("Hang it up")),
    ada.sees(door.sign, "In the garden"),
  ];
});

export const suggests = test("starts from a suggestion", (t) => {
  const ada = t.owner("Ada");
  const door = DoorSign({});
  return [
    ada.presses(button("Back at three")),
    ada.presses(button("Hang it up")),
    ada.sees(door.sign, "Back at three"),
  ];
});

export const takesDown = test("takes the sign down", (t) => {
  const ada = t.owner("Ada");
  const door = DoorSign({});
  return [
    ada.presses(button("Take the sign down")),
    ada.sees(door.sign, ""),
    ada.lacks(button("Take the sign down")),
  ];
});

export const shares = test("shows others the sign and not the draft", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const door = DoorSign({});
  return [
    ada.fills(field("Next sign"), "Gone to the bakery"),
    // Ben would have this button if the draft were his too.
    ben.lacks(button("Hang it up")),
    ada.presses(button("Hang it up")),
    ben.sees(door.sign, "Gone to the bakery"),
    ben.presses(button("Take the sign down")),
    ada.sees(door.sign, ""),
  ];
});

export const readsOnly = test("lets a reader write, but not hang up", (t) => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const door = DoorSign({});
  return [
    ben.fills(field("Next sign"), "Party tonight"),
    ben.presses(button("Hang it up")).refused("role"),
    ben.presses(button("Take the sign down")).refused("role"),
    ada.sees(door.sign, "Baby asleep. Please knock softly."),
  ];
});

export const ignoresBlank = test("ignores a blank text", (t) => {
  const ada = t.owner("Ada");
  const door = DoorSign({});
  return [
    ada.sends(door.hangUp, { text: "   " }),
    ada.sees(door.sign, "Baby asleep. Please knock softly."),
  ];
});
