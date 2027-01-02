/** Three people say who paid what and settle the trip among them. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";

import Profile from "../testing/profile.tsx";
import { Full } from "./full.fixture.tsx";
import TripSplit from "./main.tsx";

export const settles = test("splits what three people paid", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const trip = TripSplit({});
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ben.sends(trip.join, { name: "Ben" }),
    cleo.sends(trip.join, { name: "Cleo" }),
    ada.presses(button("I paid: Cabin by the lake, two nights")),
    ben.presses(button("I paid: Groceries for the weekend")),
    // $318.00 and $86.45 make $404.45. Ben pays the two cents that remain,
    // because Ben paid for the groceries.
    cleo.sees(trip.people, [
      { name: "Ada", cents: 18319 },
      { name: "Ben", cents: -4838 },
      { name: "Cleo", cents: -13481 },
    ]),
    ada.sees(trip.mine, 18319),
    cleo.sees(trip.mine, -13481),

    // The button knows what the page will say after the press.
    cleo.sees(
      button("I gave it to Ada").all["data-pending-text"],
      ["You are settled"],
    ),
    cleo.presses(button("I gave it to Ada")),
    cleo.sees(trip.mine, 0),
    ada.sees(trip.mine, 4838),
    ada.presses(button("I got it from Ben")),
    ben.sees(trip.mine, 0),

    // A payment that was recorded by mistake can go again.
    cleo.presses(button("Take back")),
    ada.sees(trip.mine, 13481),
  ];
});

export const absent = test("leaves out who was not there", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const trip = TripSplit({});
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ben.sends(trip.join, { name: "Ben" }),
    cleo.sends(trip.join, { name: "Cleo" }),
    ben.presses(button("I paid: Rowing boat, three hours")),
    ada.presses(button("Without me: Rowing boat, three hours")),
    ada.sees(trip.people, [
      { name: "Ada", cents: 0 },
      { name: "Ben", cents: 2250 },
      { name: "Cleo", cents: -2250 },
    ]),
    ada.presses(button("With me: Rowing boat, three hours")),
    ben.sees(trip.people, (p) => p[1].cents === 3000),
  ];
});

/** The amounts in this test were computed by hand. */
export const changes = test("stays right when the trip changes", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const dan = t.writer("Dan");
  const trip = TripSplit({});
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ben.sends(trip.join, { name: "Ben" }),
    cleo.sends(trip.join, { name: "Cleo" }),
    dan.sends(trip.join, { name: "Dan" }),
    ada.presses(button("I paid: Cabin by the lake, two nights")),
    ben.presses(button("I paid: Groceries for the weekend")),
    cleo.presses(button("I paid: Gas for the car")),
    dan.presses(button("I paid: Rowing boat, three hours")),
    cleo.presses(button("Without me: Rowing boat, three hours")),
    ada.sends(trip.add, { title: "Ice cream", amount: "7.01" }),
    // Groceries, gas and ice cream leave 1, 2 and 1 cents over.
    ben.sees(trip.people, [
      { name: "Ada", cents: 19407 },
      { name: "Ben", cents: -4449 },
      { name: "Cleo", cents: -6365 },
      { name: "Dan", cents: -8593 },
    ]),

    // Dan may record neither more nor less than the plan says.
    dan.sends(trip.record, ({ read }) => ({
      from: read(trip.people)[3].person,
      to: read(trip.people)[0].person,
      cents: 0.5,
    })).refused("handler"),
    dan.presses(button("I gave it to Ada")),
    dan.sees(trip.mine, 0),

    // Then Dan says that the ice cream was without them.
    dan.presses(button("Without me: Ice cream")),
    ben.sees(trip.people, [
      { name: "Ada", cents: 10755 },
      { name: "Ben", cents: -4507 },
      { name: "Cleo", cents: -6423 },
      { name: "Dan", cents: 175 },
    ]),

    // The ice cream goes after that payment.
    ada.presses(button("Not paid by me: Ice cream")),
    ada.presses(button("Remove: Ice cream")),
    ben.sees(trip.people, [
      { name: "Ada", cents: 10289 },
      { name: "Ben", cents: -4274 },
      { name: "Cleo", cents: -6190 },
      { name: "Dan", cents: 175 },
    ]),

    // Three payments bring everybody to zero.
    cleo.presses(button("I gave it to Ada")),
    ben.presses(button("I gave it to Ada")),
    ben.presses(button("I gave it to Dan")),
    ben.sees(trip.people, (p) => p.every((one) => one.cents === 0)),
  ];
});

/** With two quick presses, the page sends an event twice. */
export const twice = test("two quick presses count as one", (t) => {
  const ada = t.owner("Ada");
  const trip = TripSplit({});
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ada.sends(
      trip.claim,
      ({ read }) => ({ expense: read(trip.expenses)[0] }),
    ),
    ada.sends(
      trip.claim,
      ({ read }) => ({ expense: read(trip.expenses)[0] }),
    ),
    // The second press on "Remove" hits the next expense, which can come back.
    ada.presses(button("Remove: Groceries for the weekend")),
    ada.presses(button("Remove: Gas for the car")),
    ada.presses(button("Undo")),
    ada.lacks(button("Undo")),
    ada.sees(trip.expenses, [
      { title: "Cabin by the lake, two nights" },
      { title: "Rowing boat, three hours" },
      { title: "Gas for the car", cents: 5230 },
    ]),
    ada.fills(field("What for"), "Tea"),
    ada.fills(field("Amount"), "3.20"),
    ada.presses(button("Add")),
    // A browser submits the form with the same press, and that empties it.
    ada.presses(control("form", "Something else")),
    ada.presses(button("Add")).refused("handler"),
    ada.sees(trip.expenses, (e) => e.length === 4 && e[3].title === "Tea"),
  ];
});

export const ownWord = test("nobody speaks for somebody else", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const trip = TripSplit({});
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ben.sends(trip.join, { name: "Ben" }),
    ada.presses(button("I paid: Gas for the car")),
    ben.lacks(button("I paid: Gas for the car")),
    ben.sends(
      trip.claim,
      ({ read }) => ({ expense: read(trip.expenses)[2] }),
    ).refused("handler"),
    ben.sends(
      trip.unclaim,
      ({ read }) => ({ expense: read(trip.expenses)[2] }),
    ).refused("handler"),

    // Cleo is not one of the two people of this payment.
    cleo.sends(trip.record, ({ read }) => ({
      from: read(trip.people)[1].person,
      to: read(trip.people)[0].person,
      cents: 2615,
    })).refused("handler"),

    // Ben presses, and the same event comes a second time.
    ben.presses(button("I gave it to Ada")),
    ben.sends(trip.record, ({ read }) => ({
      from: read(trip.people)[1].person,
      to: read(trip.people)[0].person,
      cents: 2615,
    })).refused("handler"),
    ada.sees(trip.people, (p) => p[0].cents === 0),

    // Cleo cannot take it back either.
    cleo.lacks(button("Take back")),
    cleo.sends(
      trip.takeBack,
      ({ read }) => ({ transfer: read(trip.transfers)[0] }),
    ).refused("handler"),
    ada.presses(button("Take back")),
    ada.sees(trip.transfers, []),
  ];
});

export const members = test("only who has joined changes the list", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const trip = TripSplit({});
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ben.lacks(button("Remove: Gas for the car")),
    ben.sends(
      trip.removeExpense,
      ({ read }) => ({ expense: read(trip.expenses)[2] }),
    ).refused("handler"),
    ada.presses(button("Remove: Gas for the car")),
    ben.sends(trip.putBack, undefined).refused("handler"),
    ada.sees(trip.expenses, (e) => e.length === 3),
    ada.presses(button("Undo")),
    ada.sees(trip.expenses, (e) => e.length === 4),
  ];
});

export const adds = test("adds something that the sender paid", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const trip = TripSplit({});
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ben.sends(trip.join, { name: "Ben" }),
    ben.fills(field("What for"), "Ice cream"),
    ben.fills(field("Amount"), "a lot"),
    ben.sends(trip.add, { title: "Ice cream", amount: "a lot" })
      .refused("handler"),
    ben.fills(field("Amount"), "7,01"),
    ben.presses(button("Add")),
    ada.sees(trip.total, 50876),
    ada.sees(trip.people, [
      { name: "Ada", cents: -350 },
      { name: "Ben", cents: 350 },
    ]),

    // A wrong entry goes in two steps. What somebody has paid stays.
    ada.lacks(button("Remove: Ice cream")),
    ada.sends(
      trip.removeExpense,
      ({ read }) => ({ expense: read(trip.expenses)[4] }),
    ).refused("handler"),
    ben.presses(button("Not paid by me: Ice cream")),
    ben.presses(button("Remove: Ice cream")),
    ada.sees(trip.total, 50175),
  ];
});

export const typed = test("takes a typed name beside a profile", (t) => {
  const ada = t.owner("Ada");
  const card = Profile({});
  const trip = TripSplit({ profile: card });
  return [
    ada.sends(card.rename, { displayName: "Ada Lovelace" }),
    ada.sends(trip.join, { name: "Countess" }),
    ada.sees(trip.people, [{ name: "Countess" }]),
  ];
});

export const pages = test("shows 30 expenses at once", (t) => {
  const ada = t.owner("Ada");
  const trip = TripSplit({
    expenses: [
      { title: "Lunch 1", icon: "🥪", cents: 100 },
      { title: "Lunch 2", icon: "🥪", cents: 100 },
      { title: "Lunch 3", icon: "🥪", cents: 100 },
      { title: "Lunch 4", icon: "🥪", cents: 100 },
      { title: "Lunch 5", icon: "🥪", cents: 100 },
      { title: "Lunch 6", icon: "🥪", cents: 100 },
      { title: "Lunch 7", icon: "🥪", cents: 100 },
      { title: "Lunch 8", icon: "🥪", cents: 100 },
      { title: "Lunch 9", icon: "🥪", cents: 100 },
      { title: "Lunch 10", icon: "🥪", cents: 100 },
      { title: "Lunch 11", icon: "🥪", cents: 100 },
      { title: "Lunch 12", icon: "🥪", cents: 100 },
      { title: "Lunch 13", icon: "🥪", cents: 100 },
      { title: "Lunch 14", icon: "🥪", cents: 100 },
      { title: "Lunch 15", icon: "🥪", cents: 100 },
      { title: "Lunch 16", icon: "🥪", cents: 100 },
      { title: "Lunch 17", icon: "🥪", cents: 100 },
      { title: "Lunch 18", icon: "🥪", cents: 100 },
      { title: "Lunch 19", icon: "🥪", cents: 100 },
      { title: "Lunch 20", icon: "🥪", cents: 100 },
      { title: "Lunch 21", icon: "🥪", cents: 100 },
      { title: "Lunch 22", icon: "🥪", cents: 100 },
      { title: "Lunch 23", icon: "🥪", cents: 100 },
      { title: "Lunch 24", icon: "🥪", cents: 100 },
      { title: "Lunch 25", icon: "🥪", cents: 100 },
      { title: "Lunch 26", icon: "🥪", cents: 100 },
      { title: "Lunch 27", icon: "🥪", cents: 100 },
      { title: "Lunch 28", icon: "🥪", cents: 100 },
      { title: "Lunch 29", icon: "🥪", cents: 100 },
      { title: "Lunch 30", icon: "🥪", cents: 100 },
      { title: "Lunch 31", icon: "🥪", cents: 100 },
    ],
  });
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ada.lacks(button("I paid: Lunch 1")),
    ada.sees(button("I paid: Lunch 2").count, 1),
    ada.sees(button("I paid: Lunch 31").count, 1),
    ada.sees(trip.total, 3100),
    ada.presses(button("Earlier")),
    ada.lacks(button("I paid: Lunch 31")),
    ada.presses(button("I paid: Lunch 1")),
    // The second of two quick presses finds nothing earlier.
    ada.sends(trip.turn, { by: -30 }),
    ada.sees(button("I paid: Lunch 2").count, 1),
    ada.presses(button("Later")),
    ada.lacks(button("Not paid by me: Lunch 1")),
    ada.sees(button("I paid: Lunch 31").count, 1),
    // Something new is at the end, so the page goes there.
    ada.presses(button("Earlier")),
    ada.sends(trip.add, { title: "Ice cream", amount: "7.01" }),
    ada.sees(button("Not paid by me: Ice cream").count, 1),
  ];
});

export const full = test("takes 300 expenses and no more", (t) => {
  const ada = t.owner("Ada");
  const trip = Full({ expenses: [] });
  return [
    ada.sends(trip.join, { name: "Ada" }),
    ada.sends(trip.fill, { count: 299 }),
    ada.sends(trip.add, { title: "Ice cream", amount: "7.01" }),
    ada.sends(trip.add, { title: "Coffee", amount: "3.20" }).refused("handler"),
    ada.sees(trip.count, 300),
  ];
});
