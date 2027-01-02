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
    ada.presses(button("Water Ivy")),
    ada.sees(sill.plants, [{ name: "Ivy", when: "Water in 3 days" }]),
    ada.sees(sill.summary, "No plant needs water today."),
    wait({ days: 2 }),
    ada.sees(sill.plants, [{ name: "Ivy", when: "Water tomorrow" }]),
    wait({ days: 3 }),
    ada.sees(sill.plants, [{ name: "Ivy", when: "2 days late" }]),
    ada.sees(sill.summary, "1 plant needs water today."),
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
    ada.sees(sill.summary, "1 plant needs water today."),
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
