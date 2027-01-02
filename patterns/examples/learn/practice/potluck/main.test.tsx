/** Guests offer dishes, change their minds and come with empty hands. */

import { button, field, test } from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import Potluck from "./main.tsx";

export const fills = test("an offer fills a plate for everybody", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const party = Potluck({});
  return [
    ada.sees(party.missing, 12),
    ben.lacks(button("Bring: Cake")),
    ada.sends(party.join, { name: "Ada" }),
    ben.sends(party.join, { name: "Ben" }),
    ada.presses(button("Bring: Green salad")),
    ada.presses(button("Bring: Ice")),
    ada.fills(field("Note: Green salad"), " with walnuts "),
    ben.sees(party.missing, 10),
    ben.lacks(button("Bring: Ice")),
    ben.sees(party.guests, [
      { name: "Ada", brings: "🥗 Green salad (with walnuts), 🧊 Ice" },
      { name: "Ben", brings: "Is still thinking" },
    ]),
  ];
});

export const race = test("only the first of two offers counts", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const party = Potluck({});
  return [
    ada.sends(party.join, { name: "Ada" }),
    ben.sends(party.join, { name: "Ben" }),
    ben.sends(
      party.offer,
      ({ read }) => ({ dish: read(party.places)[7].dish }),
    ),
    // Ada's page still showed the empty plate when she pressed it.
    ada.sends(
      party.offer,
      ({ read }) => ({ dish: read(party.places)[7].dish }),
    ).refused("handler"),
    // Ben's second press arrives late.
    ben.sends(
      party.offer,
      ({ read }) => ({ dish: read(party.places)[7].dish }),
    ),
    ada.sees(party.guests, [
      { name: "Ada", brings: "Is still thinking" },
      { name: "Ben", brings: "🍰 Cake" },
    ]),
    ada.sends(party.withdraw, ({ read }) => ({ offer: read(party.offers)[0] }))
      .refused("handler"),
    ada.sends(
      party.setNote,
      ({ read }) => ({ offer: read(party.offers)[0], note: "burnt" }),
    ).refused("handler"),
  ];
});

export const withdraws = test("a withdrawn dish is missing again", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const party = Potluck({});
  return [
    ada.sends(party.join, { name: "Ada" }),
    ben.sends(party.join, { name: "Ben" }),
    ben.presses(button("Bring: Cake")),
    ben.fills(field("Something else"), "Pickled plums"),
    ben.presses(field("Something else")),
    ada.sees(party.places, (p) => p.length === 13),
    ada.sees(party.missing, 11),
    ben.presses(button("Withdraw: Cake")),
    ada.presses(button("Bring: Cake")),
    // Nobody asked for the plums, so they leave no empty plate.
    ben.presses(button("Withdraw: Pickled plums")),
    ada.sees(party.places, (p) => p.length === 12),
    ada.sees(party.missing, 11),
  ];
});

export const emptyHands = test("a guest may bring nothing", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const party = Potluck({});
  return [
    ben.sends(party.comeEmpty, undefined).refused("handler"),
    ben.sends(party.join, { name: "Ben" }),
    ben.presses(button("I bring only myself")),
    ben.sends(party.comeEmpty, undefined),
    ada.sees(party.guests, [{ name: "Ben", brings: "Brings a good appetite" }]),
    ada.sees(party.missing, 12),
    // He finds some chairs in the cellar.
    ben.presses(button("Bring: Folding chairs")),
    ada.sees(party.guests, [{ name: "Ben", brings: "🪑 Folding chairs" }]),
    ben.presses(button("Withdraw: Folding chairs")),
    ada.sees(party.guests, [{ name: "Ben", brings: "Brings a good appetite" }]),
  ];
});

export const staysHome =
  test("somebody who cannot come leaves no trace", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const party = Potluck({});
    return [
      ada.sends(party.join, { name: "Ada" }),
      ben.sends(party.join, { name: "Ben" }),
      ben.presses(button("Bring: Cheese")),
      ben.presses(button("Bring: Fruit")),
      ben.sends(party.bringOther, { title: "A guitar" }),
      ada.sees(party.missing, 10),
      ben.presses(button("Take me off the list")),
      ada.sees(party.missing, 12),
      ada.sees(party.places, (p) => p.length === 12),
      ada.sees(party.guests, [{ name: "Ada" }]),
    ];
  });

export const host = test("the host decides what the table needs", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.reader("Cleo");
  const party = Potluck({});
  return [
    ben.sends(party.join, { name: "Ben" }),
    ada.fills(field("Ask for something"), "Blankets"),
    ada.presses(field("Ask for something")),
    ada.presses(button("Not needed: Ice")),
    // The second of two quick presses hits the next dish, which can come back.
    ada.presses(button("Not needed: Cake")),
    ada.presses(button("Undo")),
    ada.lacks(button("Undo")),
    ben.presses(button("Bring: Blankets")),
    ada.lacks(button("Not needed: Blankets")),
    ada.sends(
      party.askNoMore,
      ({ read }) => ({ dish: read(party.places)[10].dish }),
    ).refused("handler"),
    ben.lacks(button("Not needed: Cake")),
    ben.sends(party.ask, { title: "Champagne" }).refused("role"),
    ben.sends(party.setWhen, { when: "Now" }).refused("role"),
    cleo.sees(party.missing, 11),
    cleo.lacks(button("Bring: Cake")),
    cleo.sends(party.join, { name: "Cleo" }).refused("role"),
  ];
});

export const profiles = test("a guest appears as in their profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const party = Potluck({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Ada" }),
    ada.sends(party.join, {}),
    ada.presses(button("Bring: Cake", party)),
    ada.sends(profile.rename, { displayName: "Ada L." }),
    ben.sees(party.places, (p) => p[7].who === "Ada L."),
  ];
});
