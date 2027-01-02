/** Two cooks and a guest use the recipe at the same time. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import Profile from "../testing/profile.tsx";
import CookingTogether from "./main.tsx";

export const live = test("marks where each cook is", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const kitchen = CookingTogether({});
  return [
    ada.sends(kitchen.join, { name: "Ada" }),
    ben.sends(kitchen.join, { name: "Ben" }),
    ben.sees(control("note", "Ada, step 2").count, 0),
    ada.presses(button("Knead the dough")),
    ben.sees(control("note", "Ada, step 2").count, 1),
    ben.presses(button("Mix the filling")),
    ada.sees(control("note", "Ben, step 3").count, 1),

    // The step is done for everybody, and Ada's mark goes on to the next one.
    ada.presses(button("This is done")),
    ben.sees(kitchen.left, 5),
    ada.presses(button("Roll the wrappers")),
    ben.sees(control("note", "Ada, step 2").count, 0),
    ben.sees(control("note", "Ada, step 5").count, 1),

    // Ben's mark moves too, and disappears when Ben steps away.
    ben.presses(button("Stir the dipping sauce")),
    ada.sees(control("note", "Ben, step 3").count, 0),
    ada.sees(control("note", "Ben, step 4").count, 1),
    ben.presses(button("Step away")),
    ada.sees(control("note", "Ben, step 4").count, 0),
    ada.sees(kitchen.left, 5),
  ];
});

export const reader = test("lets a reader look and not change", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const kitchen = CookingTogether({});
  return [
    cleo.presses(button("Knead the dough")),
    cleo.lacks(button("This is done")),
    cleo.presses(button("Salt the cabbage, done")),
    cleo.lacks(button("Not done yet")),
    ada.sees(kitchen.left, 6),
    ada.sees(control("note", "Cleo, step 2").count, 0),
  ];
});

export const batches = test("takes a step back, and starts again", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.reader("Cleo");
  const kitchen = CookingTogether({});
  return [
    ben.presses(button("Salt the cabbage, done")),
    ben.presses(button("Not done yet")),
    ada.sees(kitchen.left, 7),

    ben.presses(button("This is done")),
    ben.presses(button("Knead the dough")),
    ben.presses(button("This is done")),
    ben.presses(button("Mix the filling")),
    ben.presses(button("This is done")),
    ben.presses(button("Stir the dipping sauce")),
    ben.presses(button("This is done")),
    ben.presses(button("Roll the wrappers")),
    ben.presses(button("This is done")),
    ben.presses(button("Fold the dumplings")),
    ben.presses(button("This is done")),
    ada.lacks(button("Start another batch")),
    ben.presses(button("Fry and steam")),
    ben.presses(button("This is done")),
    ada.sees(kitchen.left, 0),

    cleo.lacks(button("Start another batch")),
    cleo.sends(kitchen.nextBatch, undefined).refused("role"),
    ada.presses(button("Start another batch")),
    ben.sees(kitchen.left, 7),
    // Ada has done the first step when the same press of Ben arrives.
    ada.presses(button("Salt the cabbage")),
    ada.presses(button("This is done")),
    ben.sends(kitchen.nextBatch, undefined),
    ben.sees(kitchen.left, 6),
  ];
});

export const typed = test("cooks under a typed name beside a profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const card = Profile({});
  const kitchen = CookingTogether({ profile: card });
  return [
    ada.sends(card.rename, { displayName: "Ada Lovelace" }),

    // Without a name, a cook can read the steps and has no mark.
    ben.presses(button("Mix the filling", kitchen)),
    ada.sees(control("note", ", step 3", kitchen).count, 0),
    ben.sends(kitchen.join, { name: "Benny" }),
    ben.presses(button("Mix the filling", kitchen)),
    ada.sees(control("note", "Benny, step 3", kitchen).count, 1),
  ];
});
