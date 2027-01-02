/**
 * Moves the last frost and follows a crop through its year.
 *
 * The clock of a test starts on November 14, 2023. With a last frost on January
 * 9, the garden year began on August 22, and week 12 begins today.
 */

import {
  button,
  control,
  field,
  including,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import GardenYear from "./main.tsx";

export const follows = test("follows tomatoes through the year", (t) => {
  const ada = t.owner("Ada");
  const page = GardenYear({
    frostMonth: 1,
    frostDay: 9,
    crops: [{
      name: "Tomatoes",
      color: "#dd4a30",
      sow: 12,
      sowEnd: 15,
      plant: 22,
      pick: 31,
      pickEnd: 41,
      growing: true,
    }],
  });
  return [
    ada.sees(page.jobs, [
      { task: "Sow indoors", when: "until December 4", open: true },
    ]),
    ada.presses(button("Done: Sow indoors, Tomatoes")),
    // Two weeks after the last frost.
    ada.sees(page.jobs, [
      { task: "Plant out", when: "from January 23", open: false },
    ]),
    wait({ days: 84 }),
    ada.sees(page.jobs, [
      { task: "Plant out", when: "until February 19", open: true },
    ]),
    ada.presses(button("Done: Plant out, Tomatoes")),
    // They went out two weeks late, so they are ripe two weeks late.
    ada.sees(page.jobs, [{ task: "Harvest", when: "from April 9" }]),
    wait({ days: 63 }),
    ada.sees(page.jobs, [{ task: "Harvest", open: true }]),
    ada.presses(button("Done: Harvest, Tomatoes")),
    // The next garden year begins 20 weeks before January 9, 2025.
    ada.sees(page.jobs, [
      { task: "Sow indoors", when: "from November 14", open: false },
    ]),
    wait({ days: 219 }),
    ada.sees(page.jobs, [
      { task: "Sow indoors", when: "until December 4", open: true },
    ]),
  ];
});

export const late = test("does not harvest what nobody has sown", (t) => {
  const ada = t.owner("Ada");
  const page = GardenYear({
    frostMonth: 1,
    frostDay: 9,
    crops: [
      {
        name: "Peas",
        color: "#a9d65f",
        sow: 10,
        sowEnd: 12,
        pick: 11,
        pickEnd: 30,
        growing: true,
      },
      {
        name: "Kale",
        color: "#7fa08c",
        sow: 5,
        sowEnd: 8,
        plant: 10,
        pick: 20,
        pickEnd: 40,
        growing: true,
      },
    ],
  });
  return [
    ada.sees(page.jobs, [
      // Young plants can come from the market.
      { name: "Kale", task: "Plant out", when: "until November 27" },
      { name: "Peas", task: "Sow outdoors", when: "from October 31" },
    ]),
    ada.presses(button("Show Peas")),
    ada.presses(button("It is growing already")),
    ada.sees(page.jobs, [
      { name: "Kale", task: "Plant out" },
      { name: "Peas", task: "Harvest", when: "until March 18", open: true },
    ]),
    ada.lacks(button("It is growing already")),
  ];
});

export const south = test("turns the year around in the south", (t) => {
  const ada = t.owner("Ada");
  const page = GardenYear({});
  return [
    ada.sees(
      page.jobs,
      including([{
        name: "Green beans",
        when: "from April 27",
        open: false,
      }]),
    ),
    ada.presses(button("My garden is south of the equator")),
    ada.sees(
      page.jobs,
      including([
        { name: "Green beans", when: "until December 21", open: true },
        { name: "Tomatoes", task: "Plant out", open: true },
        { name: "Peppers", task: "Plant out", when: "until December 7" },
      ]),
    ),
    ada.presses(button("A week later")),
    ada.presses(button("A week later")),
    ada.sees(
      page.jobs,
      including([{ name: "Green beans", when: "until January 4" }]),
    ),
  ];
});

// This garden year has 52 weeks and two days, and today is the first of the two.
export const turn = test("begins the next garden year on its day", (t) => {
  const ada = t.owner("Ada");
  const page = GardenYear({
    frostMonth: 4,
    frostDay: 4,
    crops: [{
      name: "Leeks",
      color: "#7fa08c",
      sow: 0,
      sowEnd: 3,
      pick: 30,
      pickEnd: 40,
      growing: true,
    }],
  });
  return [
    ada.sees(page.jobs, [{ when: "from November 16", open: false }]),
    wait({ days: 1 }),
    ada.sees(page.jobs, [{ when: "from November 16", open: false }]),
    wait({ days: 1 }),
    ada.sees(page.jobs, [{ when: "until December 6", open: true }]),
    ada.presses(button("A week earlier")),
    ada.sees(page.jobs, [{ when: "until November 29", open: true }]),
  ];
});

export const takesBack = test("takes back a step", (t) => {
  const ada = t.owner("Ada");
  const page = GardenYear({
    frostMonth: 1,
    frostDay: 9,
    crops: [{
      name: "Radishes",
      color: "#e4567e",
      sow: 10,
      sowEnd: 20,
      pick: 15,
      pickEnd: 25,
      growing: true,
    }],
  });
  return [
    ada.presses(button("Done: Sow outdoors, Radishes")),
    // Five weeks from today, and not five weeks from the first possible day.
    ada.sees(page.jobs, [{ task: "Harvest", when: "from December 19" }]),
    ada.presses(button("Show Radishes")),
    ada.presses(button("Take back: Sown")),
    ada.sees(page.jobs, [{ task: "Sow outdoors", open: true }]),
    ada.presses(button("Not this year")),
    ada.sees(page.jobs, []),
    // A removal takes two steps.
    ada.presses(button("Remove Radishes for good")),
    ada.presses(button("Keep Radishes")),
    ada.presses(button("Grow Radishes again")),
    ada.sees(page.jobs, [{ name: "Radishes" }]),
    ada.presses(button("Show Radishes")),
    ada.presses(button("Not this year")),
    ada.presses(button("Remove Radishes for good")),
    ada.presses(button("Yes, remove Radishes")),
    ada.sees(page.crops, []),
  ];
});

export const adds = test("adds a crop from a seed packet", (t) => {
  const ada = t.owner("Ada");
  const page = GardenYear({ frostMonth: 1, frostDay: 9, crops: [] });
  return [
    ada.presses(button("Add it to the beds")).refused("handler"),
    ada.fills(field("Crop"), " Basil "),
    ada.fills(field("Weeks from the last frost"), "6"),
    ada.fills(field("Weeks until it is ripe"), "1"),
    ada.presses(button("Add it to the beds")).refused("handler"),
    // A browser submits the form with the same press. The name stays.
    ada.presses(control("form", "Add a crop")).refused("handler"),
    ada.fills(field("Weeks until it is ripe"), "12"),
    ada.fills(field("Weeks from the last frost"), ""),
    ada.presses(button("Add it to the beds")).refused("handler"),
    ada.fills(field("Weeks from the last frost"), "6"),
    ada.presses(button("Add it to the beds")),
    ada.presses(control("form", "Add a crop")),
    ada.sees(page.crops, [
      { name: "Basil", sow: 14, sowEnd: 17, pick: 26, pickEnd: 30 },
    ]),
    ada.sees(page.jobs, [{ name: "Basil", when: "from November 28" }]),
    ada.fills(field("Crop"), "Dill"),
    ada.presses(button("after")),
    ada.presses(button("Add it to the beds")),
    ada.presses(control("form", "Add a crop")),
    ada.sees(page.crops, [{ name: "Basil" }, { name: "Dill", sow: 26 }]),
    // Sown ten weeks after the last frost, this is ripe in the next garden year.
    ada.fills(field("Crop"), "Leeks"),
    ada.fills(field("Weeks from the last frost"), "10"),
    ada.fills(field("Weeks until it is ripe"), "20"),
    ada.presses(button("Add it to the beds")).refused("handler"),
    // Three weeks in pots, and ripe after two.
    ada.fills(field("Weeks until it is ripe"), "2"),
    ada.presses(control("checkbox", "Start it in pots indoors")),
    ada.presses(button("Add it to the beds")).refused("handler"),
  ];
});
