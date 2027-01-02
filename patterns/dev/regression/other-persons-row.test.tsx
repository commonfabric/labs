/** Changes rows that their author and one other person may read. */

import { button, control, test } from "@commonfabric/pattern-language/test";

import Subject from "./other-persons-row.tsx";

export const removed = test("a button removes another person's row", (t) => {
  const lee = t.owner("Lee");
  const sam = t.writer("Sam");
  const subject = Subject({ baker: lee });
  return [
    sam.sends(subject.add, { text: "Too dry" }),
    sam.sends(subject.add, { text: "Too wet" }),
    lee.presses(button("Drop Too dry")),
    sam.sees(control("note", "Review", subject).all.textContent, ["Too wet"]),
    lee.presses(button("Discard Too wet")),
    sam.sees(control("note", "Review", subject).all.textContent, []),
  ];
});

export const unrelated = test(
  "another person's row does not decide that a row goes",
  (t) => {
    const lee = t.owner("Lee");
    const sam = t.writer("Sam");
    const kim = t.writer("Kim");
    const subject = Subject({ baker: lee });
    return [
      sam.sends(subject.add, { text: "Too dry" }),
      kim.sends(subject.add, { text: "Very stale" }),
      lee.sends(subject.dropIfStale, { text: "Too dry" }).refused("policy"),
      sam.sees(control("note", "Review", subject).all.textContent, ["Too dry"]),
    ];
  },
);

export const noted = test(
  "a private note does not decide that another person's row goes",
  (t) => {
    const lee = t.owner("Lee");
    const sam = t.writer("Sam");
    const subject = Subject({ baker: lee });
    return [
      sam.sends(subject.add, { text: "Too dry" }),
      lee.sends(subject.extend, { text: "one" }),
      lee.presses(button("Drop Too dry if noted")).refused("policy"),
      lee.sees(control("note", "Review", subject).all.textContent, ["Too dry"]),
    ];
  },
);

export const extended =
  test("a first private note extends the default", (t) => {
    const lee = t.owner("Lee");
    const sam = t.writer("Sam");
    const subject = Subject({ baker: lee });
    return [
      sam.sends(subject.extend, { text: "one" }),
      sam.sends(subject.extend, { text: "two" }),
      sam.sees(control("status", "Note").textContent, "start one two"),
    ];
  });
