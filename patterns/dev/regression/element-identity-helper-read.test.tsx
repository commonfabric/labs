/** Checks row identity before a helper reads the admitted panels. */

import { button, test } from "@commonfabric/pattern-language/test";

import Subject from "./element-identity-helper-read.tsx";

/** A repeated row and its namesake both leave the two panels intact. */
export const admissions =
  test("reads names even through the fallback list", (t) => {
    const owner = t.owner("Ada");
    const subject = Subject({
      candidates: [{ name: "a" }, { name: "b" }, { name: "a" }],
    });
    return [
      owner.presses(button("Admit 0")),
      owner.presses(button("Admit 1")),
      owner.sees(subject.panels, 2),
      owner.presses(button("Admit 0")),
      owner.sees(subject.panels, 2),
      owner.presses(button("Admit 2")),
      owner.sees(subject.panels, 2),
      owner.presses(button("Fallback 0")),
      owner.presses(button("Fallback 1")),
      owner.sees(subject.fallback, 2),
      owner.presses(button("Fallback 2")),
      owner.sees(subject.fallback, 2),
    ];
  });
