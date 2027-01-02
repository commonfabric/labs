/**
 * Checks the way of a bottle from the hand to the sea. A test cannot send an
 * event to an instance that a handler created, so `bottle.test.tsx` checks who
 * can read a letter.
 */

import { button, field, test } from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import Shore from "./main.tsx";

export const floats = test("a bottle goes from the hand to the sea", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const shore = Shore({});
  return [
    ada.sends(shore.join, { name: "Ada" }),
    ben.sends(shore.join, { name: "Ben" }),
    cleo.sends(shore.join, { name: "Cleo" }),
    ada.lacks(button("For Ada")),
    ada.presses(button("For Ben")),
    ada.lacks(button("For Cleo")),
    ada.sees(field("Your letter").count, 1),
    // Until it floats, nobody else sees the bottle on the page.
    ben.lacks(button("Open the letter from Ada")),
    cleo.lacks(button("Bottle for Ben from Ada")),
    ada.sends(shore.throwIn, ({ read }) => ({ find: read(shore.finds)[0] })),
    cleo.sees(button("Bottle for Ben from Ada").count, 1),
    ben.sees(shore.finds, [{ opened: false }]),
    ben.presses(button("Open the letter from Ada")),
    ben.sees(button("Roll up the letter from Ada").count, 1),
    // It is no longer new for Ben, and nothing changes for the others.
    ben.sees(shore.finds, [{ opened: true }]),
    cleo.sees(shore.finds, [{ opened: false }]),
    ben.presses(button("Roll up the letter from Ada")),
    ben.sees(button("Open the letter from Ada").count, 1),
    ada.sees(button("For Cleo").count, 1),
  ];
});

export const hands = test("a bottle belongs to its writer", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const shore = Shore({});
  return [
    ada.sends(shore.join, { name: "Ada" }),
    ada.sees(shore.people, [{ name: "Ada" }]),
    ben.sends(shore.take, ({ read }) => ({ to: read(shore.people)[0] }))
      .refused("handler"),
    ben.sends(shore.join, { name: "Ben" }),
    ben.sends(shore.take, ({ read }) => ({ to: read(shore.people)[0] })),
    ben.sends(shore.take, ({ read }) => ({ to: read(shore.people)[0] }))
      .refused("handler"),
    ada.sends(shore.throwIn, ({ read }) => ({ find: read(shore.finds)[0] }))
      .refused("handler"),
    ada.sends(shore.putBack, ({ read }) => ({ find: read(shore.finds)[0] }))
      .refused("handler"),
    ben.presses(button("Put the bottle back")),
    ada.sees(shore.finds, []),
    ben.sends(shore.take, ({ read }) => ({ to: read(shore.people)[0] })),
    ben.sends(shore.throwIn, ({ read }) => ({ find: read(shore.finds)[0] })),
    ben.sends(shore.putBack, ({ read }) => ({ find: read(shore.finds)[0] }))
      .refused("handler"),
  ];
});

export const visitor = test("a reader only walks along", (t) => {
  const ada = t.owner("Ada");
  const kim = t.reader("Kim");
  const shore = Shore({});
  return [
    ada.sends(shore.join, { name: "Ada" }),
    kim.sees(button("For Ada").count, 0),
  ];
});

export const shared = test("a name that only some may read", (t) => {
  const ada = t.owner("Ada");
  const ben = t.owner("Ben");
  const profile = Profile({ friends: [ada] });
  const shore = Shore({
    people: [
      { principal: ada, name: "Ada" },
      { principal: ben, name: "Ben", profile },
    ],
  });
  return [
    ben.sends(profile.rename, { displayName: "Benno" }),
    ben.sends(profile.hide, undefined),
    // The server would refuse Ada the page if a button took the private name.
    ada.sees(button("For Ben", shore).count, 1),
    ben.presses(button("For Ada", shore)),
    ben.sends(shore.throwIn, ({ read }) => ({ find: read(shore.finds)[0] })),
    ada.presses(button("Open the letter from Ben", shore)),
    ada.sees(button("Roll up the letter from Ben", shore).count, 1),
    ada.presses(button("For Ben", shore)),
    ada.sees(button("Put the bottle back", shore).count, 1),
  ];
});
