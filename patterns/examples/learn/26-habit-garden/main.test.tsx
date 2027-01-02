/**
 * Waters, sows and digs up, alone and as two people. A test does not press
 * buttons inside `Plant`, so it sends the events that these buttons send.
 */

import { button, test, wait } from "@commonfabric/pattern-language/test";
import HabitGarden from "./main.tsx";

export const grows =
  test("a plant grows for each person who keeps the habit", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const garden = HabitGarden({
      habits: [{ name: "Floss", kind: "tulip", earlier: 12 }],
    });
    return [
      ada.sees(garden.summary, "0 of 1 in bloom"),
      ada.sends(
        garden.water,
        ({ read }) => ({ habit: read(garden.habits)[0] }),
      ),
      ben.sees(garden.summary, "0 of 1 in bloom"),
      ben.sends(
        garden.water,
        ({ read }) => ({ habit: read(garden.habits)[0] }),
      ),
      ada.sees(garden.summary, "1 of 1 in bloom"),
      // A second press on the same day takes back only what Ben gave.
      ben.sends(
        garden.water,
        ({ read }) => ({ habit: read(garden.habits)[0] }),
      ),
      ada.sees(garden.summary, "0 of 1 in bloom"),
    ];
  });

export const joins = test("waters with and without a name", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const garden = HabitGarden({
    habits: [{ name: "Floss", kind: "tulip", earlier: 12 }],
  });
  return [
    ada.sends(
      garden.water,
      ({ read }) => ({ habit: read(garden.habits)[0] }),
    ),
    ada.sees(garden.summary, "0 of 1 in bloom"),
    ada.sends(garden.join, { name: "Mom" }),
    ada.sees(garden.people, [{ name: "Mom" }]),
    cleo.sends(garden.join, { name: "Cleo" }).refused("role"),
  ];
});

export const droops = test("a plant is thirsty after three dry days", (t) => {
  const ada = t.owner("Ada");
  const garden = HabitGarden({
    habits: [{ name: "Floss", kind: "tulip", earlier: 12 }],
  });
  return [
    ada.sends(garden.water, ({ read }) => ({ habit: read(garden.habits)[0] })),
    wait({ days: 2 }),
    ada.sees(garden.summary, "0 of 1 in bloom"),
    wait({ days: 1 }),
    ada.sees(garden.summary, "0 of 1 in bloom, 1 thirsty"),
    ada.sends(garden.water, ({ read }) => ({ habit: read(garden.habits)[0] })),
    // Watering on another day adds to the first time.
    ada.sees(garden.summary, "1 of 1 in bloom"),
  ];
});

export const sowsAndDigsUp = test("sows a habit and digs it up", (t) => {
  const ada = t.owner("Ada");
  const garden = HabitGarden({
    habits: [{ name: "Read", kind: "cosmos", earlier: 9 }],
  });
  return [
    ada.sends(garden.sow, { name: "  ", kind: "tulip" }).refused("handler"),
    ada.sends(garden.sow, { name: " Floss ", kind: "tulip" }),
    ada.sees(garden.habits, [
      { name: "Read", kind: "cosmos" },
      { name: "Floss", kind: "tulip" },
    ]),
    ada.sends(garden.water, ({ read }) => ({ habit: read(garden.habits)[1] })),
    ada.lacks(button("Dig up Floss")),
    ada.presses(button("Tidy the bed")),
    ada.presses(button("Dig up Floss")),
    ada.sees(garden.habits, [{ name: "Read" }]),
    // A second quick press must not reach another plant.
    ada.lacks(button("Dig up Read")),
  ];
});

export const readersOnlyLook = test("a reader cannot water", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const garden = HabitGarden({});
  return [
    ada.sees(garden.summary, "2 of 4 in bloom"),
    cleo.sends(garden.water, ({ read }) => ({ habit: read(garden.habits)[0] }))
      .refused("role"),
    cleo.lacks(button("Tidy the bed")),
  ];
});
