/** Exercises Home's catalog filter without a host-supplied directory. */

import { button, test } from "@commonfabric/pattern-language/test";

import { Catalog } from "./home.tsx";

export const list =
  test("Home separates saved, deleted and other rooms", (t) => {
    const ada = t.owner("Ada");
    const home = Catalog({});
    return [
      ada.sees(home.studio, true),
      ada.sees(home.school, true),
      ada.sees(home.old, false),
      ada.sends(home.show, {
        membership: "saved",
        kind: "loom",
        query: " NORTH ",
      }),
      ada.sees(home.studio, false),
      ada.sees(home.school, true),
      ada.presses(button("Deleted")),
      ada.sees(home.school, false),
      ada.sees(home.old, true),
      ada.sees(home.future, false),
      ada.presses(button("Other states")),
      ada.sees(home.old, false),
      ada.sees(home.future, true),
    ];
  });
