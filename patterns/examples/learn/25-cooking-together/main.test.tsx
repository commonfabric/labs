/** Two cooks and a guest use the recipe at the same time. */

import { button, control, test } from "@commonfabric/pattern-language/test";
import CookingTogether from "./main.tsx";

export const live = test("marks where each cook is", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const kitchen = CookingTogether({});
  return [
    ben.sees(control("note", "Guest, step 2").count, 0),
    ada.presses(button("Knead the dough")),
    ben.sees(control("note", "Guest, step 2").count, 1),
    ben.presses(button("Mix the filling")),
    ada.sees(control("note", "Guest, step 3").count, 1),

    // The step is done for everybody, and Ada's mark is gone.
    ada.presses(button("This is done")),
    ben.sees(kitchen.left, 5),
    ben.sees(control("note", "Guest, step 2").count, 0),

    // Ben's mark moves with him and disappears when he steps away.
    ben.presses(button("Stir the dipping sauce")),
    ada.sees(control("note", "Guest, step 3").count, 0),
    ada.sees(control("note", "Guest, step 4").count, 1),
    ben.presses(button("Step away")),
    ada.sees(control("note", "Guest, step 4").count, 0),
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
    ada.sees(control("note", "Guest, step 2").count, 0),
  ];
});
