/** Reads a captured number under scoped, object and text guards. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./guard-capture-read.tsx";

/** The same capture is reachable through four guard shapes. */
export const guards = test("reads under guarded conditions", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ other: 1, text: "x" });
  return [
    owner.sees(subject.scopedAnd, 1),
    owner.sees(subject.looseNot, 2),
    owner.sees(subject.textCondition, 1),
    owner.sees(subject.recordIf, 1),
  ];
});
