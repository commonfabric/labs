/** Compares an event row to a selected row by identity. */

import { button, test } from "@commonfabric/pattern-language/test";

import Subject from "./member-identity-argument.tsx";

/** Equal names on distinct rows must compare differently. */
export const identity = test("passes a selected row and its lookalike", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ panels: [{ name: "a" }, { name: "a" }] });
  return [
    owner.presses(button("Compare a 0")),
    owner.sees(subject.found, "same"),
    owner.presses(button("Compare a 1")),
    owner.sees(subject.found, "different"),
  ];
});
