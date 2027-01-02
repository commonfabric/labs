/** Uses the chores, the dinners, the groceries and the calendar together. */

import {
  button,
  field,
  including,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import Profile from "../testing/profile.tsx";
import Household from "./main.tsx";

// The clock of a test starts on a Tuesday evening, November 14, 2023.

export const today = test("opens with today and goes on tomorrow", (t) => {
  const ada = t.owner("Ada");
  const home = Household({});
  return [
    ada.sees(home.dinner, ""),
    ada.sees(home.entries, [{ title: "Swimming lesson", time: "16:30" }]),
    ada.sends(
      home.plan,
      ({ read }) => ({ dinner: read(home.dinners)[4], evening: "Tuesday" }),
    ),
    ada.sees(home.dinner, "Green curry"),
    wait({ days: 1 }),
    ada.sees(home.dinner, "Fish tacos"),
    ada.sees(home.entries, [{ title: "Library books are due", time: "" }]),
  ];
});

export const shops = test("a dinner goes on the grocery list once", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Household({ items: [{ name: "coconut milk", got: false }] });
  return [
    ada.sends(home.join, { name: "Ada" }),
    ada.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[4], day: 19675 }),
    ),
    // Coconut milk was on the list already, in other letters.
    ada.sees(home.items, [
      { name: "coconut milk", got: false },
      { name: "Curry paste", got: false },
      { name: "Green beans", got: false },
    ]),
    // Ben pressed too, before his page showed what Ada did.
    ben.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[4], day: 19675 }),
    ),
    ben.sees(home.items, (items) => items.length === 3),
    ben.sends(
      home.tick,
      ({ read }) => ({ item: read(home.items)[2], got: true }),
    ),
    ben.sends(home.putAway, undefined),
    // What was bought does not come back to the list.
    ada.sees(home.items, (items) => items.length === 2),
  ];
});

export const people = test("one list of people serves all parts", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const home = Household({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Ada" }),
    ada.sends(home.join, {}),
    ben.sends(home.join, { name: "Ben" }),
    ben.sends(home.cook, { day: 19675, on: true }),
    ada.sends(home.cook, { day: 19675, on: true }).refused("handler"),
    ben.presses(button("Done: Feed the cat", home)),
    ada.sees(home.chores, including([{ title: "Feed the cat", who: "Ada" }])),
    ben.presses(button("Undo: Feed the cat", home)),
    ada.sees(home.chores, including([{ title: "Feed the cat", who: "Ben" }])),
  ];
});

export const week = test("plans a day with its dinner and calendar", (t) => {
  const ada = t.owner("Ada");
  const home = Household({});
  return [
    ada.sends(
      home.plan,
      ({ read }) => ({ dinner: read(home.dinners)[0], evening: "Tuesday" }),
    ),
    ada.sees(home.dinner, "Lentil soup"),
    ada.sends(home.addEntry, {
      line: "9:15 Dentist",
      day: 19675,
      weekly: false,
    }),
    ada.sees(home.entries, [
      { title: "Dentist", time: "09:15" },
      { title: "Swimming lesson", time: "16:30" },
    ]),
    wait({ days: 7 }),
    ada.sees(home.entries, [{ title: "Swimming lesson", time: "16:30" }]),
  ];
});

export const guest = test("a reader looks and changes nothing", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const home = Household({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    cleo.lacks(button("Done: Wash the dishes")),
    cleo.lacks(field("What is missing")),
    cleo.sends(home.buy, { name: "Chocolate" }).refused("role"),
  ];
});
