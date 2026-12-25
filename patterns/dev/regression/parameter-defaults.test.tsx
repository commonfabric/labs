/** Checks that a default stands for an argument or a field that is absent. */

import { test } from "@commonfabric/pattern-language/test";

import ParameterDefaults from "./parameter-defaults.tsx";

/** Fields that an event or a row leaves out take their default. */
export const absent = test("a default stands for what is absent", (t) => {
  const ada = t.owner("Ada");
  const app = ParameterDefaults({});
  return [
    ada.sends(app.add, { title: "Oak" }),
    ada.sends(app.add, { title: "Elm", size: 3, times: 2 }),
    ada.sends(app.add, { title: "Ash", size: 10, times: 0 }),
    ada.sees(app.names, "Oak 10, Elm 3, Elm 3"),
    ada.sees(app.units, "Oak 10kg, Elm 10kg, Elm 10kg"),
    ada.sees(app.lines, ["Oak: 10", "Elm: 3", "Elm: 3"]),
    ada.sees(app.shown, 1),
    ada.sends(app.count, undefined),
    ada.sees(app.tens, 1),
    ada.sends(app.issue, undefined),
    ada.sees(app.tickets, "#2/2 #3/3 #4/4 #0"),
  ];
});
