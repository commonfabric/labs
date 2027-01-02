/** Several people share the chores. Each acts under their own principal. */

import { button, test, wait } from "@commonfabric/pattern-language/test";

import Profile from "../testing/profile.tsx";
import Chores from "./main.tsx";

export const takesTurns = test("passes a chore on to the next person", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Chores({});
  return [
    ada.lacks(button("Done: Wash the dishes")),
    ada.sends(home.join, { name: "Ada" }),
    ben.sends(home.join, { name: "Ben" }),
    ada.sees(home.people, [{ name: "Ada" }, { name: "Ben" }]),
    // Each chore begins with another person.
    ada.sees(home.chores, (c) => c[0].who === "Ada" && c[1].who === "Ben"),
    ada.presses(button("Done: Wash the dishes")),
    ben.sees(home.chores, (c) => c[0].who === "Ben" && c[0].left === 1),
    wait({ days: 1 }),
    ben.sees(home.chores, (c) => c[0].left === 0),
    ben.presses(button("Done: Wash the dishes")),
    ada.sees(home.chores, (c) => c[0].who === "Ada"),
  ];
});

export const leaves = test("nobody waits for a person who is away", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const grandma = t.reader("Grandma");
  const home = Chores({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    ben.sends(home.join, { name: "Ben" }),
    ada.sees(home.chores, (c) => c[0].who === "Ada" && c[1].who === "Ben"),
    ada.presses(button("Ben")),
    ada.sees(home.chores, (c) => c[0].who === "Ada" && c[1].who === "Ada"),
    // It is Ben's turn again when he is back, and he can say so himself.
    ben.presses(button("Ben")),
    ada.sees(home.chores, (c) => c[1].who === "Ben"),
    grandma.lacks(button("Ben")),
    grandma.sends(
      home.setAway,
      ({ read }) => ({ person: read(home.people)[0].person, away: true }),
    ).refused("role"),
  ];
});

export const tidies = test("keeps only the turns that still count", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Chores({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    ben.sends(home.join, { name: "Ben" }),
    ada.presses(button("Done: Wash the dishes")),
    wait({ days: 1 }),
    ada.presses(button("Done: Wash the dishes")),
    wait({ days: 1 }),
    ben.presses(button("Done: Wash the dishes")),
    ada.sees(home.turnsKept, 3),
    wait({ days: 10 }),
    // The first turn of Ada goes, and her last one stays for the undo.
    ada.presses(button("Done: Wash the dishes")),
    ada.sees(home.turnsKept, 3),
    // The second of two quick presses leaves the turn of another day alone.
    ada.sends(home.undo, ({ read }) => ({ chore: read(home.chores)[0].chore })),
    ada.sends(home.undo, ({ read }) => ({ chore: read(home.chores)[0].chore })),
    ada.sees(home.turnsKept, 2),
    ada.sees(home.chores, (c) => c[0].who === "Ada"),
    ben.presses(button("Done: Wash the dishes")),
    ben.presses(button("Undo: Wash the dishes")),
    ada.sees(home.turnsKept, 2),
  ];
});

export const ownTurns = test("a person acts only for themselves", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Chores({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    ben.sends(
      home.finish,
      ({ read }) => ({ chore: read(home.chores)[0].chore }),
    ).refused("handler"),
    ben.sends(home.join, { name: "Ben" }),
    // Ben helps with a chore that is Ada's turn.
    ben.sends(
      home.finish,
      ({ read }) => ({ chore: read(home.chores)[0].chore }),
    ),
    // The second of two quick presses counts nothing.
    ben.sends(
      home.finish,
      ({ read }) => ({ chore: read(home.chores)[0].chore }),
    ),
    ada.sees(home.turnsKept, 1),
    ada.sends(
      home.finish,
      ({ read }) => ({ chore: read(home.chores)[0].chore }),
    ).refused("handler"),
    ada.lacks(button("Undo: Wash the dishes")),
    ada.sends(home.undo, ({ read }) => ({ chore: read(home.chores)[0].chore }))
      .refused("handler"),
    ben.presses(button("Undo: Wash the dishes")),
    ada.sees(home.chores, (c) => c[0].left === 0),
  ];
});

export const roles = test("the role decides who may change what", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const grandma = t.reader("Grandma");
  const home = Chores({});
  return [
    ada.sends(home.addChore, { title: "Fold the laundry" }),
    ben.sees(home.chores, (c) => c.length === 6),
    ben.lacks(button("Remove: Fold the laundry")),
    ben.sends(home.addChore, { title: "Play" }).refused("role"),
    grandma.sends(home.join, { name: "Grandma" }).refused("role"),
    ada.presses(button("Remove: Fold the laundry")),
    ada.presses(button("Yes, remove: Fold the laundry")),
    ben.sees(home.chores, (c) => c.length === 5),
  ];
});

export const profiles = test("the name comes from the own profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const home = Chores({ profile });
  return [
    // Without a name in the profile, Ada says what she is called.
    ada.sends(home.join, {}).refused("handler"),
    ada.sends(home.join, { name: "Mom" }),
    ada.sends(profile.rename, { displayName: "Ada" }),
    ada.sees(home.people, [{ name: "Mom" }]),
    ada.sends(home.join, {}),
    ada.sees(home.people, [{ name: "Ada" }]),
    // A new name in the profile shows without another event here.
    ada.sends(profile.rename, { displayName: "Ada L." }),
    ben.sees(home.people, [{ name: "Ada L." }]),
    // Somebody who prefers another name types it.
    ada.sends(home.join, { name: "Mom" }),
    ben.sees(home.people, [{ name: "Mom" }]),
    // This test offers Ada's profile to everybody. It gives Ben no name.
    ben.sends(home.join, {}).refused("handler"),
  ];
});
