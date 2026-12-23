/** Changes the membership of a stored collection inside and after a loop. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./row-loop-snapshot.tsx";

export const pushed = test("a loop skips the rows its body adds", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ rows: [{ name: "a" }, { name: "b" }] });
  return [
    owner.sends(subject.copyEach, undefined),
    owner.sees(subject.log, ["a", "b"]),
    owner.sees(subject.names, ["a", "b", "a2", "b2"]),
  ];
});

export const removed = test("a field read before the removal stays", (t) => {
  const owner = t.owner("Ada");
  const subject = Subject({ rows: [{ name: "a" }, { name: "b" }] });
  return [
    owner.sends(subject.removeNamed, { name: "a" }),
    owner.sees(subject.log, ["a"]),
    owner.sees(subject.names, ["b"]),
  ];
});
