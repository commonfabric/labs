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
    wait({ days: 2, minutes: 2 }),
    ada.presses(button("il pane")),
    ada.presses(button("Good")),
    ada.presses(button("il sale")),
    ada.presses(button("Again")),
    ada.sees(deck.cards, [{ status: "in 4 days" }, { front: "il sale" }]),
  ];
});

export const pressesTwice = test("counts two quick presses once", (t) => {
  const ada = t.owner("Ada");
  const deck = FlashCards({
    cards: [{ front: "il pane", back: "the bread" }, {
      front: "il sale",
      back: "the salt",
    }, { front: "il vino", back: "the wine" }],
  });
  return [
    // A second press on a card leaves its back on the page.
    ada.presses(button("il pane")),
    ada.presses(button("il panethe bread")),
    ada.sends(
      deck.answer,
      ({ read }) => ({ card: read(deck.cards)[0].card, answer: "good" }),
    ),
    ada.sends(
      deck.answer,
      ({ read }) => ({ card: read(deck.cards)[0].card, answer: "good" }),
    ),
    ada.sees(deck.cards, [{ status: "in 1 day" }, { status: "new" }, {}]),
    ada.presses(button("Select il pane: the bread")),
    ada.presses(button("Remove il pane")),
    // The next card is now in the same place, and it has no such button.
    ada.lacks(button("Remove il sale")),
    ada.sees(deck.cards, [{ front: "il sale" }, { front: "il vino" }]),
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
    ada.presses(button("Select il sale: the salt")),
    ada.presses(button("Remove il sale")),
    ada.sees(deck.cards, []),
    ada.sends(deck.addCard, { text: "quattro = 2 + 2 = 4" }),
    ada.sees(deck.cards, [{ front: "quattro", back: "2 + 2 = 4" }]),
    ada.presses(button("Select quattro: 2 + 2 = 4")),
    ada.presses(button("Remove quattro")),
    ada.sees(deck.asks, undefined),
  ];
});

export const learnsAlone = test("keeps the progress of each person", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const deck = FlashCards({
    cards: [{ front: "il pane", back: "the bread" }, {
      front: "il sale",
      back: "the salt",
    }],
  });
  return [
    ben.presses(button("il pane")),
    ben.presses(button("Good")),
    ben.sees(deck.asks, "il sale"),
    ada.sees(deck.asks, "il pane"),

    // Ada removes the card that Ben has turned, and one that Ben has answered.
    ben.presses(button("il sale")),
    ada.presses(button("Select il sale: the salt")),
    ada.presses(button("Remove il sale")),
    ben.sees(deck.asks, undefined),
    ada.presses(button("Select il pane: the bread")),
    ada.presses(button("Remove il pane")),
    ada.sends(deck.addCard, { text: "il vino = the wine" }),
    ben.sees(deck.cards, [{ front: "il vino", status: "new" }]),
    ben.presses(button("il vino")),
    ben.presses(button("Good")),
    wait({ days: 1, minutes: 2 }),
    ben.sees(deck.asks, "il vino"),
  ];
});

export const turnsFirst = test("takes an answer to a turned card", (t) => {
  const ada = t.owner("Ada");
  const deck = FlashCards({ cards: [{ front: "il pane", back: "the bread" }] });
  return [
    ada.sends(
      deck.answer,
      ({ read }) => ({ card: read(deck.cards)[0].card, answer: "good" }),
    ).refused("handler"),
    ada.sends(deck.turn, ({ read }) => ({ card: read(deck.cards)[0].card })),
    ada.sends(
      deck.answer,
      ({ read }) => ({ card: read(deck.cards)[0].card, answer: "good" }),
    ),
    ada.sees(deck.cards, [{ status: "in 1 day" }]),
  ];
});

export const dueFirst = test("asks a due card before a new one", (t) => {
  const ada = t.owner("Ada");
  const deck = FlashCards({
    cards: [{ front: "il sale", back: "the salt" }, {
      front: "il pane",
      back: "the bread",
    }],
  });
  return [
    ada.sends(deck.turn, ({ read }) => ({ card: read(deck.cards)[1].card })),
    ada.presses(button("Again")),
    ada.sees(deck.asks, "il sale"),
    wait({ minutes: 2 }),
    ada.sees(deck.asks, "il pane"),
  ];
});

export const waitsForAnswer = test("keeps a turned card on the page", (t) => {
  const ada = t.owner("Ada");
  const deck = FlashCards({
    cards: [{ front: "il pane", back: "the bread" }, {
      front: "il sale",
      back: "the salt",
    }],
  });
  return [
    ada.presses(button("il pane")),
    ada.presses(button("Again")),
    ada.presses(button("il sale")),
    wait({ minutes: 2 }),
    // "il pane" is due again, but Ada is still thinking about "il sale".
    ada.sees(deck.asks, "il sale"),
    ada.presses(button("Good")),
    ada.sees(deck.asks, "il pane"),
    ada.lacks(button("Good")),
    ada.presses(button("il pane")),
    ada.presses(button("Select il pane: the bread")),
    ada.presses(button("Remove il pane")),
    ada.sees(deck.asks, undefined),
  ];
});
