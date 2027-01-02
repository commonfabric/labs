/**
 * Checks what a press asks for and what the page offers after each answer.
 *
 * No agent runs here. `mock("harness", …)` is the answer of one, and a `wait`
 * delivers it. The test calls `suggest` itself, as an agent would.
 */

import { button, mock, test, wait } from "@commonfabric/pattern-language/test";
import TripScout from "./main.tsx";

export const finds = test("shows what the agent found", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const trip = TripScout({});
  return [
    mock("harness", { ok: '{"summary":"A museum with a covered cloister."}' }),
    ada.sees(trip.looking, false),
    ada.presses(button("Find something for a rainy morning in Lisbon")),
    ben.sees(trip.looking, true),
    ben.lacks(button("Ask")),
    ada.sends(trip.suggest, {
      attempt: 1,
      title: "National Tile Museum",
      why: "The cloister is covered.",
      kind: "see",
    }),
    // An agent can repeat itself.
    ada.sends(trip.suggest, {
      attempt: 1,
      title: " National Tile Museum ",
      why: "Blue tiles.",
      kind: "see",
    }),
    ben.sees(trip.ideas, [{ title: "National Tile Museum", kind: "see" }]),
    wait(1),
    ada.sees(trip.looking, false),
    ada.sees(trip.run, {
      result: { summary: "A museum with a covered cloister." },
    }),
  ];
});

export const fails = test("offers another run after a failure", (t) => {
  const ada = t.owner("Ada");
  const trip = TripScout({});
  return [
    mock("harness", { error: "Timeout" }),
    mock("harness", { ok: '{"summary":"Two places near the river."}' }),
    ada.presses(button("Find two places for lunch in Lisbon")),
    ada.lacks(button("Try again")),
    wait(1),
    ada.sees(trip.looking, false),
    ada.presses(button("Try again")),
    ada.sees(trip.looking, true),
    wait(1),
    ada.sees(trip.run, { result: { summary: "Two places near the river." } }),
  ];
});

export const malformed =
  test("offers another run after an answer that does not fit", (t) => {
    const ada = t.owner("Ada");
    const trip = TripScout({});
    return [
      mock("harness", { ok: '{"places":["Alfama"]}' }),
      ada.presses(button("Find two places for lunch in Lisbon")),
      wait(1),
      ada.sees(trip.looking, false),
      ada.sees(trip.run, { result: undefined, stopClass: "other" }),
      ada.presses(button("Try again")),
      ada.sees(trip.looking, true),
    ];
  });

export const stops = test("takes nothing from a run after Stop", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const trip = TripScout({ place: "Porto" });
  return [
    ada.sends(trip.suggest, {
      attempt: 0,
      title: "Ribeira",
      why: "Houses by the river.",
      kind: "see",
    }).refused("handler"),
    ada.presses(button("Find a view over Porto without a queue")),
    ben.presses(button("Stop")),
    ada.sees(trip.looking, false),
    ada.sends(trip.suggest, {
      attempt: 1,
      title: "Ribeira",
      why: "Houses by the river.",
      kind: "see",
    }).refused("handler"),
    ada.sees(trip.ideas, []),
  ];
});

export const again = test("takes nothing for an older question", (t) => {
  const ada = t.owner("Ada");
  const trip = TripScout({});
  return [
    ada.presses(button("Find two places for lunch in Lisbon")),
    ada.presses(button("Stop")),
    ada.presses(button("Find a view over Lisbon without a queue")),
    ada.sends(trip.suggest, {
      attempt: 1,
      title: "Time Out Market",
      why: "Many small kitchens.",
      kind: "eat",
    }).refused("handler"),
    ada.sends(trip.suggest, {
      attempt: 2,
      title: "Miradouro da Graça",
      why: "Pine trees and a view.",
      kind: "see",
    }),
    ada.sees(trip.ideas, [{ title: "Miradouro da Graça" }]),
  ];
});

export const byHand = test("needs no agent to keep an idea", (t) => {
  const ada = t.owner("Ada");
  const trip = TripScout({});
  return [
    ada.presses(button("Keep Tram 28")),
    ada.lacks(button("Keep Tram 28")),
    ada.sends(trip.add, { title: " A swim ", why: "", kind: "do" }),
    ada.sees(trip.ideas, [{ title: "Tram 28" }, { title: "A swim" }]),
    ada.presses(button("Remove A swim")),
    ada.presses(button("Remove Tram 28")),
    ada.sees(trip.ideas, []),
  ];
});

export const onlyPresses = test("takes no wish without a press", (t) => {
  const ada = t.owner("Ada");
  const trip = TripScout({});
  return [
    ada.sends(trip.ask, { wish: "Find a boat" }).refused("policy"),
    ada.sees(trip.looking, false),
  ];
});
