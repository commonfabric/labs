/**
 * Tests each tool by itself. A test cannot put a tool on the tray, because it
 * refuses every event that stores a `PatternRef`, which a server accepts.
 */

import { button, field, test } from "@commonfabric/pattern-language/test";
import { Counter } from "./counter.tsx";
import { Dice } from "./dice.tsx";
import { Game } from "./game.tsx";
import { Leader } from "./leader.tsx";
import WidgetTray from "./main.tsx";
import { Sticky } from "./sticky.tsx";

export const score = test("says who leads in the game it is given", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const game = Game({});
  const leader = Leader({ name: "Who leads", game });
  return [
    ada.sees(leader.verdict, "No points yet"),
    ben.presses(button("Us, 0. Add a point.", game)),
    ada.sees(leader.verdict, "We lead by 1"),
    ada.presses(button("Them, 0. Add a point.", game)),
    ben.sees(leader.verdict, "All square"),
    ben.presses(button("Start again", game)),
    ada.sees(leader.verdict, "No points yet"),
  ];
});

export const dice = test("rolls a number from 1 to 6", (t) => {
  const ada = t.owner("Ada");
  const die = Dice({ name: "Dice" });
  return [
    ada.presses(button("Dice shows 6. Roll again.")),
    ada.sees(die.face, (face) => face >= 1 && face <= 6),
  ];
});

export const counter = test("never counts below zero", (t) => {
  const ada = t.owner("Ada");
  const coffee = Counter({ name: "Coffee" });
  return [
    ada.presses(button("Coffee: one less")),
    ada.sees(coffee.count, 0),
    ada.presses(button("Coffee: one more")),
    ada.sees(coffee.count, 1),
  ];
});

export const note = test("keeps what somebody wrote", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const rules = Sticky({ name: "House rules" });
  return [
    ben.fills(field("House rules"), "No phones at the table."),
    // Nobody sees a half-written rule, and Ada can write hers meanwhile.
    ada.sees(rules.text, "Whoever loses makes the tea."),
    ada.lacks(button("Keep it")),
    ben.presses(button("Keep it")),
    ben.lacks(button("Keep it")),
    ada.sees(rules.text, "No phones at the table."),
  ];
});

export const drawer = test("offers the leader only with a game", (t) => {
  const ada = t.owner("Ada");
  const tray = WidgetTray({});
  return [
    ada.sees(tray.names, []),
    ada.lacks(button("🏆 Who leads the game")),
    ada.presses(button("🏓 Score of a game")),
    ada.sees(button("🏆 Who leads the game").count, 1),
    ada.lacks(button("Set up a game night")),
  ];
});
