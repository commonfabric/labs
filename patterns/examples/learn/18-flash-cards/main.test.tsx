/** Learns two words, waits for them to come back and changes the deck. */

import { button, test, wait } from "@commonfabric/pattern-language/test";
import FlashCards from "./main.tsx";

export const comesBack = test("brings a card back when it is due", (t) => {
  const ada = t.owner("Ada");
  const deck = FlashCards({
    cards: [{ front: "il pane", back: "the bread" }, {
      front: "il sale",
      back: "the salt",
    }],
  });
  return [
    ada.sees(deck.asks, "il pane"),
    ada.lacks(button("Good")),
    ada.presses(button("il pane")),
    ada.presses(button("Good")),
    ada.sees(deck.asks, "il sale"),
    ada.presses(button("il sale")),
    ada.presses(button("Again")),
    ada.sees(deck.asks, undefined),

    // The unknown card comes back first, and the known one after a day.
    wait({ minutes: 2 }),
    ada.sees(deck.asks, "il sale"),
    ada.presses(button("il sale")),
    ada.presses(button("Easy")),
    wait({ days: 1 }),
    ada.sees(deck.asks, "il pane"),
    ada.sees(deck.cards, [
      { front: "il pane", status: "now" },
      { front: "il sale", status: "in 2 days" },
    ]),

    // Each time that the card is known, the pause gets longer.
    ada.presses(button("il pane")),
    ada.presses(button("Good")),
    ada.sees(deck.cards, [{ status: "in 2 days" }, { status: "in 2 days" }]),
  ];
});

export const changesDeck = test("adds and removes cards", (t) => {
  const ada = t.owner("Ada");
  const deck = FlashCards({ cards: [] });
  return [
    ada.sends(deck.addCard, { text: "il sale" }).refused("handler"),
    ada.sends(deck.addCard, { text: "il sale = the salt" }),
    ada.sees(deck.cards, [{ front: "il sale", back: "the salt" }]),
    ada.presses(button("il sale")),
    ada.presses(button("Good")),
    ada.presses(button("Remove il sale")),
    ada.sees(deck.cards, []),
    ada.sees(deck.asks, undefined),
  ];
});
