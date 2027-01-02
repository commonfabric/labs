/** Adds points, wins games, takes points back and clears the pad. */

import { button, control, test } from "@commonfabric/pattern-language/test";
import ScorePad from "./main.tsx";

export const wins = test("marks a won game and starts the next", (t) => {
  const ada = t.owner("Ada");
  const pad = ScorePad({ us: 85, them: 99 });
  return [
    ada.sees(control("strong", "", pad).all.textContent, ["85", "99"]),
    ada.sees(pad.standing, "They lead by 14, and need 1 more."),
    ada.presses(button("10 for Us")),
    ada.lacks(button("Mark it and deal again")),
    ada.presses(button("5 for Us")),
    ada.sees(pad.standing, "We win this game."),
    ada.lacks(button("1 for Them")),
    ada.presses(button("Mark it and deal again")),
    ada.sees(pad.usGames, 3),
    ada.sees(pad.themGames, 1),
    ada.sees(pad.us, 0),
    ada.sees(pad.them, 0),
    ada.lacks(button("Undo 5 for Us")),
  ];
});

export const undoes = test("takes back the last points once", (t) => {
  const ada = t.owner("Ada");
  const pad = ScorePad({ us: 20, them: 95 });
  return [
    ada.lacks(button("Undo 0 for Us")),
    ada.presses(button("1 for Us")),
    ada.presses(button("10 for Them")),
    ada.sees(pad.standing, "They win this game."),
    ada.presses(button("Undo 10 for Them")),
    ada.sees(pad.them, 95),
    ada.sees(pad.us, 21),
    ada.sees(pad.themGames, 1),
    ada.lacks(button("Undo 10 for Them")),
  ];
});

export const refusesLate = test("refuses points after the game is won", (t) => {
  const ada = t.owner("Ada");
  const pad = ScorePad({ us: 20, them: 21, goal: 20 });
  return [
    ada.sees(pad.standing, "They win this game."),
    ada.sends(pad.add, { side: "us", points: 1 }).refused("handler"),
    ada.presses(button("Mark it and deal again")),
    ada.sees(pad.themGames, 2),
  ];
});

export const tieGoesOn = test("needs a lead to win", (t) => {
  const ada = t.owner("Ada");
  const pad = ScorePad({ us: 21, them: 21, goal: 21 });
  return [
    ada.sees(pad.standing, "A tie at the end. Play one more round."),
    ada.presses(button("1 for Them")),
    ada.sees(pad.standing, "They win this game."),
  ];
});

export const refusesOdd = test("refuses points that are no points", (t) => {
  const ada = t.owner("Ada");
  const pad = ScorePad({});
  return [
    ada.sends(pad.add, { side: "us", points: 1.5 }).refused("handler"),
    ada.sends(pad.add, { side: "us", points: -5 }).refused("handler"),
    ada.sends(pad.add, { side: "us", points: 0 }).refused("handler"),
    ada.sends(pad.add, { side: "us", points: 1e300 }).refused("handler"),
    ada.sees(pad.us, 0),
  ];
});

export const choosesGoal = test("chooses the goal before the game", (t) => {
  const ada = t.owner("Ada");
  const pad = ScorePad({});
  return [
    ada.presses(button("Play to 21")),
    ada.sees(pad.standing, "First to 21 wins."),
    ada.presses(button("1 for Us")),
    ada.lacks(button("Play to 100")),
  ];
});

export const bigSteps = test("has larger steps in a long game", (t) => {
  const ada = t.owner("Ada");
  const pad = ScorePad({});
  return [
    ada.lacks(button("50 for Us")),
    ada.presses(button("Play to 500")),
    ada.presses(button("50 for Us")),
    ada.lacks(button("1 for Us")),
    ada.sees(pad.standing, "We lead by 50, and need 450 more."),
  ];
});

export const sharesPad = test("two people write on the same pad", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const pad = ScorePad({ us: 95 });
  return [
    ben.presses(button("5 for Us")),
    ada.sees(pad.standing, "We win this game."),
    ada.sends(pad.nextGame, undefined),
    // Ben pressed at the same moment, and the game counts once.
    ben.sends(pad.nextGame, undefined),
    ben.sees(pad.usGames, 3),
    ben.sees(pad.themGames, 1),
  ];
});

export const clears = test("asks before it clears the pad", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const pad = ScorePad({ us: 40 });
  return [
    ada.lacks(button("Yes, clear")),
    ada.presses(button("Clear the pad")),
    // Only Ada is asked.
    ben.lacks(button("Yes, clear")),
    ada.presses(button("Keep it")),
    ada.sees(pad.us, 40),
    ada.presses(button("Clear the pad")),
    ada.presses(button("Yes, clear")),
    ada.sees(pad.us, 0),
    ada.sees(pad.usGames, 0),
    ada.lacks(button("Yes, clear")),
  ];
});

export const readsOnly = test("lets a reader look, but not write", (t) => {
  const ada = t.owner("Ada");
  const ben = t.reader("Ben");
  const pad = ScorePad({});
  return [
    ben.presses(button("5 for Us")).refused("role"),
    ada.sees(pad.us, 0),
  ];
});
