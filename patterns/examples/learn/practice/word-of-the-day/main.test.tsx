/**
 * Solves and misses puzzles, and checks the marks of letters that stand twice.
 * The clock of a test starts on November 14, 2023. That is day 19675, and its
 * word is BASIL. GEESE, MAPLE and PUPPY follow.
 */

import { field, test, wait } from "@commonfabric/pattern-language/test";
import WordOfTheDay from "./main.tsx";

export const solves = test("marks a guess and finds the word", (t) => {
  const ada = t.owner("Ada");
  const game = WordOfTheDay({});
  return [
    ada.sees(game.places, "·····"),
    ada.fills(field("Your guess"), " sails "),
    ada.presses(field("Your guess")),
    // BASIL has one S, so only the first S of SAILS gets a mark.
    ada.sees(game.marks, [
      "S elsewhere, A in place, I elsewhere, L elsewhere, S absent",
    ]),
    ada.sees(game.places, "·A···"),
    ada.sees(game.stray, "I L S"),
    ada.sees(game.absent, ""),
    ada.sees(game.answer, undefined),
    ada.fills(field("Your guess"), "basil"),
    ada.presses(field("Your guess")),
    ada.sees(game.answer, "BASIL"),
    ada.lacks(field("Your guess")),
    ada.sends(game.guess, { text: "crumb", day: 19675 }).refused("handler"),
  ];
});

export const marksTwice = test("marks letters that stand twice", (t) => {
  const ada = t.owner("Ada");
  const game = WordOfTheDay({});
  return [
    // The word is GEESE.
    wait({ days: 1 }),
    ada.sends(game.guess, { text: "embed", day: 19676 }),
    ada.sees(game.stray, "E"),
    ada.sends(game.guess, { text: "eerie", day: 19676 }),
    ada.sends(game.guess, { text: "eeeee", day: 19676 }),
    ada.sees(game.marks, [
      "E elsewhere, M absent, B absent, E elsewhere, D absent",
      "E elsewhere, E in place, R absent, I absent, E in place",
      "E absent, E in place, E in place, E absent, E in place",
    ]),
    ada.sees(game.places, "·EE·E"),
    ada.sees(game.stray, ""),
    ada.sees(game.absent, "B D I M R"),

    // The word is MAPLE.
    wait({ days: 1 }),
    ada.sees(game.marks, []),
    ada.sends(game.guess, { text: "puppy", day: 19677 }),
    ada.sees(game.marks, [
      "P absent, U absent, P in place, P absent, Y absent",
    ]),
    ada.sees(game.stray, ""),
    ada.sees(game.absent, "U Y"),

    // The word is PUPPY.
    wait({ days: 1 }),
    ada.sends(game.guess, { text: "apple", day: 19678 }),
    ada.sees(game.marks, [
      "A absent, P elsewhere, P in place, L absent, E absent",
    ]),
    ada.sees(game.stray, "P"),
  ];
});

export const misses = test("ends after six tries", (t) => {
  const ada = t.owner("Ada");
  const game = WordOfTheDay({});
  return [
    ada.sends(game.guess, { text: "crumb", day: 19675 }),
    ada.sends(game.guess, { text: "otter", day: 19675 }),
    ada.sends(game.guess, { text: "mossy", day: 19675 }),
    ada.sees(game.hint, undefined),
    ada.sends(game.guess, { text: "fjord", day: 19675 }),
    ada.sees(game.hint, "An herb that goes well with tomatoes"),
    ada.sends(game.guess, { text: "plaza", day: 19675 }),
    ada.sees(game.answer, undefined),
    ada.sends(game.guess, { text: "ember", day: 19675 }),
    ada.sees(game.answer, "BASIL"),
    ada.sees(game.streak, 0),
    ada.sends(game.guess, { text: "basil", day: 19675 }).refused("handler"),
  ];
});

export const refuses = test("refuses what is no new word", (t) => {
  const ada = t.owner("Ada");
  const game = WordOfTheDay({});
  return [
    ada.sends(game.guess, { text: "", day: 19675 }).refused("handler"),
    ada.sends(game.guess, { text: "a cat", day: 19675 }).refused("handler"),
    ada.sends(game.guess, { text: "crumbs", day: 19675 }).refused("handler"),
    ada.sends(game.guess, { text: "øster", day: 19675 }).refused("handler"),
    // Two quick presses count once.
    ada.sends(game.guess, { text: "crumb", day: 19675 }),
    ada.sends(game.guess, { text: "crumb", day: 19675 }),
    ada.sends(game.guess, { text: "otter", day: 19675 }),
    ada.sends(game.guess, { text: "crumb", day: 19675 }).refused("handler"),
    ada.sees(game.guesses, ["CRUMB", "OTTER"]),
    // The page still shows yesterday when it sends this.
    wait({ days: 1 }),
    ada.sends(game.guess, { text: "basil", day: 19675 }).refused("handler"),
    ada.sees(game.guesses, []),
  ];
});

export const alone = test("gives each person their own tries", (t) => {
  const ada = t.owner("Ada");
  // A reader of the space can play too, because the tries are their own.
  const ben = t.reader("Ben");
  const game = WordOfTheDay({});
  return [
    ada.sends(game.guess, { text: "basil", day: 19675 }),
    ben.sees(game.guesses, []),
    ben.sees(game.answer, undefined),
    ben.sends(game.guess, { text: "crumb", day: 19675 }),
    ada.sees(game.guesses, ["BASIL"]),
    ada.sees(game.streak, 1),
    wait({ days: 1 }),
    ada.sees(game.streak, 1),
    ada.sends(game.guess, { text: "geese", day: 19676 }),
    ada.sees(game.streak, 2),
    ben.sees(game.streak, 0),
    // A day without the word ends the row.
    wait({ days: 2 }),
    ada.sees(game.streak, 0),
  ];
});
