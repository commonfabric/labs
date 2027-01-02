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
    cleo.sends(kitchen.nextBatch, undefined).refused("role"),
    ada.sees(kitchen.left, 6),
    ada.sees(control("note", "Cleo, step 2").count, 0),
  ];
});

export const typed = test("cooks under a typed name beside a profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const card = Profile({});
  const kitchen = CookingTogether({ profile: card });
  return [
    ada.sends(card.rename, { displayName: "Ada Lovelace" }),
    ada.sees(button("Cook as Ada Lovelace", kitchen).count, 1),

    // Without a name, a cook can read the steps and has no mark.
    ben.presses(button("Mix the filling", kitchen)),
    ada.sees(control("note", "Benny, step 3", kitchen).count, 0),
    ben.sends(kitchen.join, { name: "Benny" }),
    ben.presses(button("Mix the filling", kitchen)),
    ada.sees(control("note", "Benny, step 3", kitchen).count, 1),
  ];
});
