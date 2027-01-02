/** Three people say who paid what and settle the trip among them. */

import { button, field, test } from "@commonfabric/pattern-language/test";

import Profile from "../testing/profile.tsx";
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
    // $318.00 and $86.45 make $404.45. The cents that remain go to the first two.
    cleo.sees(trip.people, [
      { name: "Ada", cents: 18318 },
      { name: "Ben", cents: -4837 },
      { name: "Cleo", cents: -13481 },
    ]),
    ada.sees(trip.mine, 18318),
    cleo.sees(trip.mine, -13481),

    // The button knows what the page will say after the press.
    cleo.sees(
      button("I gave it to Ada").all["data-pending-text"],
      ["You are settled"],
    ),
    cleo.presses(button("I gave it to Ada")),
    cleo.sees(trip.mine, 0),
    ada.sees(trip.mine, 4837),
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
      { name: "Ada", cents: 19405 },
      { name: "Ben", cents: -4449 },
      { name: "Cleo", cents: -6363 },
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
      { name: "Ada", cents: 10754 },
      { name: "Ben", cents: -4508 },
      { name: "Cleo", cents: -6421 },
      { name: "Dan", cents: 175 },
    ]),

    // The ice cream goes after that payment.
    ada.presses(button("Not paid by me: Ice cream")),
    ada.presses(button("Remove: Ice cream")),
    ben.sees(trip.people, [
      { name: "Ada", cents: 10287 },
      { name: "Ben", cents: -4274 },
      { name: "Cleo", cents: -6188 },
      { name: "Dan", cents: 175 },
    ]),

    // Three payments bring everybody to zero.
    cleo.presses(button("I gave it to Ada")),
    ben.presses(button("I gave it to Ada")),
    ben.presses(button("I gave it to Dan")),
    ben.sees(trip.people, (p) => p.every((one) => one.cents === 0)),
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
      { name: "Ada", cents: -351 },
      { name: "Ben", cents: 351 },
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

export const typed = test("offers a typed name beside a profile", (t) => {
  const ada = t.owner("Ada");
  const card = Profile({});
  const trip = TripSplit({ profile: card });
  return [
    ada.sends(card.rename, { displayName: "Ada Lovelace" }),
    ada.sees(button("I was there too: Ada Lovelace", trip).count, 1),
    ada.sees(field("Your name", trip).count, 1),
    ada.sends(trip.join, { name: "Countess" }),
    ada.sees(trip.people, [{ name: "Countess" }]),
  ];
});
