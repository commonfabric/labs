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
    ada.lacks(button("Hang it up")),
  ];
});

export const suggests = test("starts from a suggestion", (t) => {
  const ada = t.owner("Ada");
  const door = DoorSign({});
  return [
    ada.presses(button("Back at three")),
    ada.lacks(button("Come in, it is open")),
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

export const ignoresBlank = test("ignores a blank text", (t) => {
  const ada = t.owner("Ada");
  const door = DoorSign({});
  return [
    ada.sends(door.hangUp, { text: "   " }),
    ada.sees(door.sign, "Baby asleep. Please knock softly."),
  ];
});

export const submits = test("hangs up the text on Enter", (t) => {
  const ada = t.owner("Ada");
  const door = DoorSign({});
  return [
    ada.fills(field("Next sign"), "In the garden"),
    ada.presses(control("form", "New sign")),
    ada.sees(door.sign, "In the garden"),
  ];
});
