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

export const undoes = test("an undo works until the home's midnight", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Household({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    ben.sends(home.join, { name: "Ben" }),
    ada.sends(home.moveHome, { zone: "Australia/Sydney" }),
    ada.presses(button("Done: Wash the dishes", home)),
    // The second of two quick presses does nothing.
    ada.sends(
      home.finish,
      ({ read }) => ({ chore: read(home.chores)[0].chore }),
    ),
    // For Ben it is news that somebody was faster.
    ben.sends(
      home.finish,
      ({ read }) => ({ chore: read(home.chores)[0].chore }),
    ).refused("handler"),
    ben.sends(
      home.undo,
      ({ read }) => ({ chore: read(home.chores)[0].chore }),
    ).refused("handler"),
    // A new day has begun in UTC, but not in Sydney.
    wait({ hours: 2 }),
    ada.sees(
      home.chores,
      including([{ title: "Wash the dishes", due: false }]),
    ),
    ada.presses(button("Undo: Wash the dishes", home)),
    ada.sees(home.chores, including([{ title: "Wash the dishes", due: true }])),
    ada.presses(button("Done: Wash the dishes", home)),
    // On the next day in Sydney the turn stays, and it is Ben's turn.
    wait({ hours: 13 }),
    ada.sends(
      home.undo,
      ({ read }) => ({ chore: read(home.chores)[0].chore }),
    ),
    ada.sees(
      home.chores,
      including([{ title: "Wash the dishes", who: "Ben" }]),
    ),
  ];
});

export const cooks = test("who cooks has joined, and steps back alone", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const home = Household({});
  return [
    ada.sends(home.join, { name: "Ada" }),
    ben.sends(home.cook, { day: 19675, on: true }).refused("handler"),
    ben.sends(home.join, { name: "Ben" }),
    ben.sends(home.cook, { day: 19675, on: true }),
    // This does nothing, so Ben still cooks.
    ada.sends(home.cook, { day: 19675, on: false }),
    ada.sends(home.cook, { day: 19675, on: true }).refused("handler"),
    ben.sends(home.cook, { day: 19675, on: false }),
    ada.sends(home.cook, { day: 19675, on: true }),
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

export const reasons = test("says for which dinner a thing is", (t) => {
  const ada = t.owner("Ada");
  const home = Household({ items: [{ name: "coconut milk", got: false }] });
  return [
    ada.sees(home.groceries, [
      { name: "coconut milk", reason: "for Lentil soup" },
    ]),
    ada.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[0], day: 19675 }),
    ),
    // The soup gives way to the curry, which needs coconut milk too.
    ada.sends(
      home.plan,
      ({ read }) => ({ dinner: read(home.dinners)[4], evening: "Monday" }),
    ),
    ada.sees(home.groceries, [
      { name: "coconut milk", reason: "for Green curry" },
      {
        name: "Red lentils",
        reason: "for Lentil soup, which is not planned now",
      },
      { name: "Carrots", reason: "for Lentil soup, which is not planned now" },
    ]),
  ];
});

export const many = test("a long list still opens", (t) => {
  const ada = t.owner("Ada");
  const home = Household({ items: [] });
  return [
    // The soup gets four recipes, one after the other, of sixty things each. A test
    // cannot compute a text, so they are written out.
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
    ada.sends(
      home.writeNeeds,
      ({ read }) => ({
        dinner: read(home.dinners)[0],
        needs:
          "j100,j101,j102,j103,j104,j105,j106,j107,j108,j109,j110,j111,j112,j113,j114,j115,j116,j117,j118,j119,j120,j121,j122,j123,j124,j125,j126,j127,j128,j129,j130,j131,j132,j133,j134,j135,j136,j137,j138,j139,j140,j141,j142,j143,j144,j145,j146,j147,j148,j149,j150,j151,j152,j153,j154,j155,j156,j157,j158,j159",
      }),
    ),
    ada.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[0], day: 19675 }),
    ),
    ada.sends(
      home.writeNeeds,
      ({ read }) => ({
        dinner: read(home.dinners)[0],
        needs:
          "k100,k101,k102,k103,k104,k105,k106,k107,k108,k109,k110,k111,k112,k113,k114,k115,k116,k117,k118,k119,k120,k121,k122,k123,k124,k125,k126,k127,k128,k129,k130,k131,k132,k133,k134,k135,k136,k137,k138,k139,k140,k141,k142,k143,k144,k145,k146,k147,k148,k149,k150,k151,k152,k153,k154,k155,k156,k157,k158,k159",
      }),
    ),
    ada.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[0], day: 19675 }),
    ),
    ada.sends(
      home.writeNeeds,
      ({ read }) => ({
        dinner: read(home.dinners)[0],
        needs:
          "l100,l101,l102,l103,l104,l105,l106,l107,l108,l109,l110,l111,l112,l113,l114,l115,l116,l117,l118,l119,l120,l121,l122,l123,l124,l125,l126,l127,l128,l129,l130,l131,l132,l133,l134,l135,l136,l137,l138,l139,l140,l141,l142,l143,l144,l145,l146,l147,l148,l149,l150,l151,l152,l153,l154,l155,l156,l157,l158,l159",
      }),
    ),
    ada.sends(
      home.shopFor,
      ({ read }) => ({ dinner: read(home.dinners)[0], day: 19675 }),
    ),
    ada.sees(
      home.groceries,
      (items) =>
        items.length === 240 && items[239].reason === "for Lentil soup",
    ),
    // A recipe that is too long could not go on the list in one press.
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
