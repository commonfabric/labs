/** Tests a choice between a row and nothing where the type does not name the list. */

import { test } from "@commonfabric/pattern-language/test";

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
    owner.sees(subject.after, [{ text: "done" }, { text: "Call" }]),
    owner.sees(subject.before, [{ text: "Bake" }, { text: "open" }]),
    owner.sees(subject.nullable, [{ text: "done" }, { text: "Call" }]),
    owner.sees(subject.second, [{ text: "Dust" }]),
    owner.sees(subject.notes, [{ text: "Milk" }, { text: "hidden" }]),
    owner.sends(subject.rename, { title: "Boil" }),
    owner.sees(subject.before, [{ text: "Boil" }, { text: "open" }]),
    owner.sees(subject.second, [{ text: "Dust" }]),
  ];
});
