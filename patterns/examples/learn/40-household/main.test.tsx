/** Uses the chores, the dinners, the groceries and the calendar together. */

import {
  button,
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

export const clock = test("a chore is done until the home's midnight", (t) => {
  const ada = t.owner("Ada");
  const home = Household({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    ada.sends(home.moveHome, { zone: "Nowhere/Town" }).refused("handler"),
    // It is 9:13 on Wednesday in Sydney, and Tuesday evening in UTC.
    ada.sends(home.moveHome, { zone: "Australia/Sydney" }),
    ada.presses(button("Done: Feed the cat", home)),
    // A new day has begun in UTC, but not in Sydney.
    wait({ hours: 2 }),
    ada.sees(home.chores, including([{ title: "Feed the cat", due: false }])),
    wait({ hours: 13 }),
    ada.sees(home.chores, including([{ title: "Feed the cat", due: true }])),
  ];
});

export const undone = test("an undo brings back whose turn it was", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Household({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    ben.sends(home.join, { name: "Ben" }),
    ben.presses(button("Done: Feed the cat", home)),
    wait({ days: 1 }),
    ada.presses(button("Done: Feed the cat", home)),
    wait({ days: 1 }),
    // It is Ben's turn, and Ada does it once more.
    ada.presses(button("Done: Feed the cat", home)),
    ada.presses(button("Undo: Feed the cat", home)),
    ada.sees(home.chores, including([{ title: "Feed the cat", who: "Ben" }])),
  ];
});

export const travels = test("nobody waits for a person who is away", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Household({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    ben.sends(home.join, { name: "Ben" }),
    ada.sees(home.chores, including([{ title: "Feed the cat", who: "Ben" }])),
    ada.sends(
      home.setAway,
      ({ read }) => ({ person: read(home.people)[1], away: true }),
    ),
    ada.sees(home.chores, including([{ title: "Feed the cat", who: "Ada" }])),
    // Ben did it longest ago, so it is his turn when he is back.
    ben.sends(
      home.setAway,
      ({ read }) => ({ person: read(home.people)[1], away: false }),
    ),
    ada.sees(home.chores, including([{ title: "Feed the cat", who: "Ben" }])),
  ];
});

export const changes = test("a changed recipe asks for the new things", (t) => {
  const ada = t.owner("Ada");
  const home = Household({ items: [] });
  return [
    ada.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[0], day: 19675 }),
    ),
    ada.sees(home.items, (items) => items.length === 3),
    ada.sends(
      home.tick,
      ({ read }) => ({ item: read(home.items)[0], got: true }),
    ),
    ada.sends(home.putAway, undefined),
    ada.sends(
      home.writeNeeds,
      ({ read }) => ({
        dinner: read(home.dinners)[0],
        needs: "Red lentils, Carrots, Coconut milk, Cumin",
      }),
    ),
    ada.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[0], day: 19675 }),
    ),
    // The lentils are at home and do not come back.
    ada.sees(home.items, [
      { name: "Carrots", got: false },
      { name: "Coconut milk", got: false },
      { name: "Cumin", got: false },
    ]),
  ];
});

export const many = test("sixty ingredients still fit one press", (t) => {
  const ada = t.owner("Ada");
  const home = Household({ items: [] });
  return [
    // A test cannot compute a text, so this one is written out.
    ada.sends(
      home.writeNeeds,
      ({ read }) => ({
        dinner: read(home.dinners)[0],
        needs:
          "i100,i101,i102,i103,i104,i105,i106,i107,i108,i109,i110,i111,i112,i113,i114,i115,i116,i117,i118,i119,i120,i121,i122,i123,i124,i125,i126,i127,i128,i129,i130,i131,i132,i133,i134,i135,i136,i137,i138,i139,i140,i141,i142,i143,i144,i145,i146,i147,i148,i149,i150,i151,i152,i153,i154,i155,i156,i157,i158,i159",
      }),
    ),
    ada.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[0], day: 19675 }),
    ),
    ada.sees(home.items, (items) => items.length === 60),
    ada.sends(
      home.writeNeeds,
      ({ read }) => ({
        dinner: read(home.dinners)[0],
        needs:
          "i100,i101,i102,i103,i104,i105,i106,i107,i108,i109,i110,i111,i112,i113,i114,i115,i116,i117,i118,i119,i120,i121,i122,i123,i124,i125,i126,i127,i128,i129,i130,i131,i132,i133,i134,i135,i136,i137,i138,i139,i140,i141,i142,i143,i144,i145,i146,i147,i148,i149,i150,i151,i152,i153,i154,i155,i156,i157,i158,i159,i160",
      }),
    ).refused("handler"),
  ];
});

export const times = test("reads the time in front of an entry", (t) => {
  const ada = t.owner("Ada");
  const home = Household({ entries: [] });
  return [
    ada.sends(home.addEntry, {
      line: "3:30 pm Piano",
      day: 19675,
      weekly: false,
    }),
    ada.sends(home.addEntry, {
      line: "12am New year",
      day: 19675,
      weekly: false,
    }),
    ada.sends(home.addEntry, { line: "9.05 Yoga", day: 19675, weekly: false }),
    ada.sends(home.addEntry, {
      line: "3 friends for lunch",
      day: 19675,
      weekly: false,
    }),
    ada.sends(home.addEntry, {
      line: "24:00 Nothing",
      day: 19675,
      weekly: false,
    }),
    ada.sends(home.addEntry, { line: "16:45", day: 19675, weekly: false })
      .refused("handler"),
    ada.sees(home.entries, [
      { title: "3 friends for lunch", time: "" },
      { title: "24:00 Nothing", time: "" },
      { title: "New year", time: "00:00" },
      { title: "Yoga", time: "09:05" },
      { title: "Piano", time: "15:30" },
    ]),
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
    cleo.sends(home.buy, { name: "Chocolate" }).refused("role"),
  ];
});
