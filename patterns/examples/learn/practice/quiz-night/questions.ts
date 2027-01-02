/** The questions that a new quiz starts with. Every answer is a number. */

import type { Default } from "@commonfabric/pattern-language";

export interface Question {
  text: string;
  unit: string;

  /**
   * The right number. For these questions it is no secret: it is stored here,
   * in a list that everybody in the space can read. A question that a player
   * asked has none, and its right number is among the closed answers.
   */
  number?: number;

  /** Set when the game has opened the answers. */
  opened?: boolean;
}

export type Questions = Default<Question[], [
  {
    text: "How many steps lead to the top of the Eiffel Tower?";
    unit: "steps";
    number: 1665;
  },
  {
    text: "How many bones does a grown person have?";
    unit: "bones";
    number: 206;
  },
  {
    text: "How many seconds did the first flight of the Wright brothers last?";
    unit: "seconds";
    number: 12;
  },
  {
    text: "How many squares of any size are on a chessboard?";
    unit: "squares";
    number: 204;
  },
  {
    text: "How many meters above the sea is the top of Mount Everest?";
    unit: "meters";
    number: 8849;
  },
  {
    text: "How many teeth does a grown dog have?";
    unit: "teeth";
    number: 42;
  },
  {
    text: "How many seconds does light need from the Sun to the Earth?";
    unit: "seconds";
    number: 499;
  },
  {
    text: "How many kilometers is it around the Earth at the equator?";
    unit: "kilometers";
    number: 40075;
  },
]>;
