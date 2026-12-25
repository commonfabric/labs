/** Tests a choice between a row and nothing where the type does not name the list. */

import { control, test } from "@commonfabric/pattern-language/test";

import Subject from "./row-or-nothing.tsx";

/** The chosen row is the one of its own list, and a handler can change it. */
export const choices = test("keeps the row that a choice gives", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({
    open: [{ title: "Bake", done: true }, { title: "Call", done: false }],
    closed: [{ title: "Dust", done: true }],
    notes: [{ text: "Milk", hidden: false }, { text: "Gift", hidden: true }],
  });
  return [
    owner.sees(control("group", "After").textContent, "done;Call;"),
    owner.sees(control("group", "Before").textContent, "Bake;open;"),
    owner.sees(control("group", "Nullable").textContent, "done;Call;"),
    owner.sees(control("group", "Second").textContent, "Dust;"),
    owner.sees(control("group", "Notes").textContent, "Milk;hidden;"),
    owner.sends(subject.rename, { title: "Boil" }),
    owner.sees(control("group", "Before").textContent, "Boil;open;"),
    owner.sees(control("group", "Second").textContent, "Dust;"),
  ];
});
