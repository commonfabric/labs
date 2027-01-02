/** Waters plants and moves the clock to see when they need water again. */

import { button, field, test, wait } from "@commonfabric/pattern-language/test";
import PlantCare from "./main.tsx";

export const waters = test("a plant needs water again after its days", (t) => {
  const ada = t.owner("Ada");
  const sill = PlantCare({
    plants: [{ name: "Ivy", kind: "fern", everyDays: 3 }],
  });
  return [
    ada.sees(sill.plants, [{ name: "Ivy", when: "Water today" }]),
    ada.sees(sill.summary, "Water today: 1 of 1 plants"),
    ada.presses(button("Water Ivy")),
    ada.sees(sill.plants, [{ name: "Ivy", when: "Water in 3 days" }]),
    ada.sees(sill.summary, "Water today: 0 of 1 plants"),
    wait({ days: 2 }),
    ada.sees(sill.plants, [{ name: "Ivy", when: "Water tomorrow" }]),
    wait({ days: 3 }),
    ada.sees(sill.plants, [{ name: "Ivy", when: "2 days late" }]),
    ada.sees(sill.summary, "Water today: 1 of 1 plants"),
  ];
});

export const corrects = test("takes the day from a date field", (t) => {
  const ada = t.owner("Ada");
  const sill = PlantCare({
    plants: [{ name: "Ivy", kind: "fern", everyDays: 3 }],
  });
  return [
    ada.presses(button("Water Ivy")),
    ada.presses(button("Change Ivy")),
    ada.fills(field("Days between waterings"), "10"),
    ada.sees(sill.plants, [{ name: "Ivy", when: "Water in 10 days" }]),
    ada.fills(field("Last watered"), "2000-01-31"),
    ada.sees(sill.summary, "Water today: 1 of 1 plants"),
    // The page writes no day into the field while somebody types there.
    ada.sees(field("Last watered").value, "2023-11-14"),
    // After "Water", the field would show a day that is not right any more.
    ada.presses(button("Water Ivy")),
    ada.lacks(field("Last watered")),
    ada.presses(button("Change Ivy")),
    ada.sees(field("Last watered").value, "2023-11-14"),
    ada.presses(button("Remove this plant")),
    ada.sees(sill.plants, []),
    ada.lacks(field("Last watered")),
  ];
});

export const addsPlant = test("adds a plant that has a name", (t) => {
  const ada = t.owner("Ada");
  const sill = PlantCare({ plants: [] });
  return [
    ada.sends(sill.add, { name: " " }).refused("handler"),
    ada.sends(sill.add, { name: "Monstera" }),
    ada.sees(sill.plants, [{ name: "Monstera", when: "Water today" }]),
  ];
});

// Tests begin on November 14, 2023 in UTC. In Sydney it can be the 15th.
export const ahead = test("takes a day that has begun only in Sydney", (t) => {
  const ada = t.owner("Ada");
  const sill = PlantCare({
    plants: [{ name: "Ivy", kind: "fern", everyDays: 3 }],
  });
  return [
    ada.presses(button("Change Ivy")),
    ada.fills(field("Last watered"), "2023-11-15"),
    ada.sees(sill.plants, [{ name: "Ivy", when: "Water in 4 days" }]),
  ];
});
