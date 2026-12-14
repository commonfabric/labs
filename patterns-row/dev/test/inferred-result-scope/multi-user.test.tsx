/** Keeps inferred results scoped to each viewer. */

import { test } from "@commonfabric/pattern-language/test";

import Subject from "./main.tsx";

/** Bob sees his slots before and after writing. Alice keeps hers. */
export const users = test("isolates all five inferred views", (t) => {
  const owner = t.owner("Alice");
  const bob = t.writer("Bob");
  const subject = Subject({});
  return [
    owner.sends(subject.setSecret, { value: "alice-secret" }),
    owner.sends(subject.setNote, { value: "alice-note" }),
    owner.sees(subject.passThrough, "alice-secret"),
    owner.sees(subject.shout, "ALICE-SECRET"),
    owner.sees(subject.tagged, { who: "alice-secret", n: 1 }),
    owner.sees(subject.coalesced, "alice-secret"),
    owner.sees(subject.holder, { note: "alice-note" }),
    bob.sees(subject.passThrough, ""),
    bob.sees(subject.shout, ""),
    bob.sees(subject.tagged, { who: "", n: 1 }),
    bob.sees(subject.coalesced, ""),
    bob.sees(subject.holder, { note: "" }),
    bob.sends(subject.setSecret, { value: "bob-secret" }),
    bob.sends(subject.setNote, { value: "bob-note" }),
    bob.sees(subject.passThrough, "bob-secret"),
    bob.sees(subject.shout, "BOB-SECRET"),
    bob.sees(subject.tagged, { who: "bob-secret", n: 1 }),
    bob.sees(subject.coalesced, "bob-secret"),
    bob.sees(subject.holder, { note: "bob-note" }),
    owner.sees(subject.passThrough, "alice-secret"),
    owner.sees(subject.shout, "ALICE-SECRET"),
    owner.sees(subject.tagged, { who: "alice-secret", n: 1 }),
    owner.sees(subject.coalesced, "alice-secret"),
    owner.sees(subject.holder, { note: "alice-note" }),
  ];
});

/** Writing a seeded field replaces the seed for the caller only. */
export const seeded =
  test("keeps changes to a supplied name local to the writer", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const subject = Subject({ secret: "seed" });
    return [
      ada.sees(subject.passThrough, "seed"),
      ben.sees(subject.passThrough, "seed"),
      ada.sends(subject.setSecret, { value: "Ada" }),
      ben.sees(subject.passThrough, "seed"),
      ben.sends(subject.setSecret, { value: "Ben" }),
      ada.sees(subject.passThrough, "Ada"),
      ben.sees(subject.passThrough, "Ben"),
    ];
  });
