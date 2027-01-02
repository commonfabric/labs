/**
 * Feeds the cat as two people, and checks who can remove what.
 *
 * The clock of a test starts on November 14, 2023, at 5:13 PM in New York.
 * `cf test` does not draw parts, so what a button in a part does is tested with
 * the event that it sends.
 */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import Profile from "../../testing/profile.tsx";
import { Curve } from "./curve.tsx";
import { Full } from "./full.fixture.tsx";
import OurCat from "./main.tsx";

export const door = test("the page says who fed the cat and when", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = OurCat({});
  return [
    ada.sees(page.answer, "Not yet"),
    ada.sees(page.meal, "dinner"),
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.presses(button("I fed the cat")),
    ben.sees(page.answer, "Yes"),
    ben.sees(page.given, [{ who: "Ada", when: "today at 5:13 PM" }]),
    // At 5:13 in the morning, breakfast is due. Dinner was yesterday.
    wait({ hours: 12 }),
    ben.sees(page.meal, "breakfast"),
    ben.sees(page.answer, "Not yet"),
    ben.sees(page.last, "yesterday at 5:13 PM"),
    ben.presses(button("I fed the cat")),
    ada.sees(page.given, [{ who: "Ben", when: "today at 5:13 AM" }]),
  ];
});

export const both = test("two people who feed at once both see it", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    // Ben's page still said "Not yet" when he pressed.
    ada.sends(page.feed, undefined),
    ben.sends(page.feed, undefined),
    ada.sees(page.answer, "Yes, 2 times"),
    ben.sees(page.answer, "Yes, 2 times"),
    ada.sees(page.given, [{ who: "Ada" }, { who: "Ben" }]),
    ben.sees(page.given, [{ who: "Ada" }, { who: "Ben" }]),
  ];
});

export const quick = test("two quick presses are one meal", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.presses(button("I fed the cat")),
    ada.presses(button("I fed the cat again")),
    ada.sees(page.answer, "Yes"),
    // Later, the same press means a second helping.
    wait({ minutes: 15 }),
    ada.presses(button("I fed the cat again")),
    ada.sees(page.answer, "Yes, 2 times"),
  ];
});

export const night = test("dinner after midnight is still dinner", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    // 1:13 in the morning.
    wait({ hours: 8 }),
    ada.sees(page.meal, "dinner"),
    ada.presses(button("I fed the cat")),
    ada.sees(page.answer, "Yes"),
    wait({ hours: 3 }),
    ada.sees(page.meal, "breakfast"),
    ada.sees(page.answer, "Not yet"),
  ];
});

export const meals = test("a cat can have one, two or three meals", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.feed, undefined),
    ada.sends(page.setCat, { meals: "3" }),
    ada.sees(page.meal, "dinner"),
    ada.sees(page.answer, "Yes"),
    wait({ hours: 18 }),
    ada.sees(page.meal, "lunch"),
    ada.sees(page.answer, "Not yet"),
    ada.sends(page.setCat, { meals: "1" }),
    ada.sees(page.meal, "the meal of the day"),
    ada.sends(page.setCat, { meals: "0" }).refused("handler"),
    ada.sends(page.setCat, { meals: "many" }).refused("handler"),
    ada.sees(page.meals, 1),
  ];
});

export const zone = test("the meal depends on where the cat lives", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.feed, undefined),
    ada.sends(page.setZone, { zone: "Asia/Tokyo" }),
    ada.sees(page.meal, "breakfast"),
    ada.sees(page.given, [{ when: "today at 7:13 AM" }]),
    ada.sends(page.setZone, { zone: "Moon/Crater" }).refused("handler"),
    ada.sees(page.zone, "Asia/Tokyo"),
  ];
});

export const mistakes = test("a person removes what they entered", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const cleo = t.writer("Cleo");
  const page = OurCat({});
  return [
    ben.sends(page.join, { name: "Ben" }),
    cleo.sends(page.join, { name: "Cleo" }),
    ben.presses(button("I fed the cat")),
    cleo.lacks(button("More: the meal from today at 5:13 PM")),
    ben.presses(button("More: the meal from today at 5:13 PM")),
    ben.presses(button("Remove this meal")),
    cleo.sees(page.answer, "Not yet"),

    ben.fills(field("Kilograms"), "4.35"),
    ben.presses(button("Save weight")),
    cleo.lacks(button("More: the weight of 2023-11-14")),
    ben.presses(button("More: the weight of 2023-11-14")),
    ben.presses(button("Remove the weight of 2023-11-14")),
    cleo.sees(page.weights, []),

    // An owner who has not joined removes anything too.
    cleo.presses(button("I fed the cat")),
    ada.presses(button("More: the meal from today at 5:13 PM")),
    ada.presses(button("Remove this meal")),
    cleo.sees(page.answer, "Not yet"),
  ];
});

export const double =
  test("a double click removes one row and not the next", (t) => {
    const ada = t.owner("Ada");
    const page = OurCat({});
    return [
      ada.sends(page.join, { name: "Ada" }),
      ada.fills(field("Kilograms"), "4.35"),
      ada.presses(button("Save weight")),
      ada.fills(field("Kilograms"), "4.2"),
      ada.fills(field("Day of the weight"), "2023-10-02"),
      ada.presses(button("Save weight")),

      // Only one row at a time shows its button.
      ada.presses(button("More: the weight of 2023-10-02")),
      ada.presses(button("More: the weight of 2023-11-14")),
      ada.lacks(button("Remove the weight of 2023-10-02")),
      ada.presses(button("Remove the weight of 2023-11-14")),
      ada.lacks(button("Remove the weight of 2023-10-02")),
      ada.sees(page.weights, [{ day: "2023-10-02" }]),

      ada.presses(button("I fed the cat")),
      wait({ minutes: 15 }),
      ada.presses(button("I fed the cat again")),
      ada.presses(button("More: the meal from today at 5:13 PM")),
      ada.presses(button("More: the meal from today at 5:28 PM")),
      ada.sees(button("Remove this meal").count, 1),
      ada.presses(button("Remove this meal")),
      ada.lacks(button("Remove this meal")),
      ada.sees(page.answer, "Yes"),
    ];
  });

export const crafted =
  test("nobody removes what somebody else entered", (t) => {
    const ada = t.owner("Ada");
    const ben = t.writer("Ben");
    const cleo = t.writer("Cleo");
    const page = OurCat({});
    return [
      ben.sends(page.join, { name: "Ben" }),
      cleo.sends(page.join, { name: "Cleo" }),
      ben.sends(page.feed, undefined),
      ben.fills(field("Kilograms"), "4.35"),
      ben.presses(button("Save weight")),
      ben.fills(field("What for"), "Yearly check"),
      ben.presses(button("Save visit")),
      ben.sends(page.addLine, { part: "food", text: "Half a can" }),

      // No button of the page sends these events.
      cleo.sends(
        page.removeFeeding,
        ({ read }) => ({ feeding: read(page.feedings)[0] }),
      ).refused("handler"),
      cleo.sends(
        page.removeWeight,
        ({ read }) => ({ weight: read(page.weights)[0] }),
      ).refused("handler"),
      cleo.sends(
        page.removeVisit,
        ({ read }) => ({ visit: read(page.visits)[0] }),
      )
        .refused("handler"),
      cleo.sends(page.removeLine, ({ read }) => ({ line: read(page.lines)[0] }))
        .refused("handler"),
      cleo.sends(
        page.removeAnyFeeding,
        ({ read }) => ({ feeding: read(page.feedings)[0] }),
      ).refused("role"),
      cleo.sends(
        page.removeAnyWeight,
        ({ read }) => ({ weight: read(page.weights)[0] }),
      ).refused("role"),
      cleo.sends(
        page.removeAnyVisit,
        ({ read }) => ({ visit: read(page.visits)[0] }),
      ).refused("role"),
      cleo.sends(
        page.removeAnyLine,
        ({ read }) => ({ line: read(page.lines)[0] }),
      )
        .refused("role"),
      cleo.sends(
        page.removePerson,
        ({ read }) => ({ person: read(page.people)[0] }),
      ).refused("role"),

      // The owner can send each of them.
      ada.sends(
        page.removeAnyFeeding,
        ({ read }) => ({ feeding: read(page.feedings)[0] }),
      ),
      ada.sends(
        page.removeAnyWeight,
        ({ read }) => ({ weight: read(page.weights)[0] }),
      ),
      ada.sends(
        page.removeAnyVisit,
        ({ read }) => ({ visit: read(page.visits)[0] }),
      ),
      ada.sends(
        page.removeAnyLine,
        ({ read }) => ({ line: read(page.lines)[0] }),
      ),
      ben.sees(page.feedings, []),
      ben.sees(page.weights, []),
      ben.sees(page.visits, []),
      ben.sees(page.lines, []),
    ];
  });

export const own = test("a writer removes their visit and their line", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = OurCat({});
  return [
    ben.sends(page.join, { name: "Ben" }),
    ben.fills(field("What for"), "Yearly check"),
    ben.presses(button("Save visit")),
    ben.sends(page.addLine, { part: "calls", text: "  Ada, 555 0142 " }),
    ben.sees(page.lines, [{ part: "calls", text: "Ada, 555 0142" }]),
    // Somebody who has left the page can still take back what they wrote.
    ben.sends(page.leave, undefined),
    ben.sends(
      page.removeVisit,
      ({ read }) => ({ visit: read(page.visits)[0] }),
    ),
    ben.sends(page.removeLine, ({ read }) => ({ line: read(page.lines)[0] })),
    ada.sees(page.visits, []),
    ada.sees(page.lines, []),
  ];
});

export const weights = test("weights are in the order of their days", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ben.sends(page.join, { name: "Ben" }),
    ada.fills(field("Kilograms"), "4,2 kg"),
    ada.presses(button("Save weight")),
    ada.sees(page.weights, [{ day: "2023-11-14", grams: 4200 }]),
    ben.fills(field("Kilograms"), "4"),
    ben.fills(field("Day of the weight"), "2023-10-02"),
    ben.presses(button("Save weight")),
    ben.sees(page.weights, [{ grams: 4200 }, {
      day: "2023-10-02",
      grams: 4000,
    }]),
    // In a browser, the press on the button submits the form too.
    ben.presses(control("form", "Add a weight")),
    // The same day again corrects the sender's own weight, and nobody else's.
    ada.fills(field("Kilograms"), "4.35"),
    ada.presses(button("Save weight")),
    ben.fills(field("Kilograms"), "4.3"),
    ben.presses(button("Save weight")),
    ben.sees(page.weights, (rows) => rows.length === 3),
    ben.sees(page.weights, (rows) => rows[0].grams + rows[1].grams === 8650),
  ];
});

export const line = test("the curve says how much the weight changed", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const curve = Curve({
    today: "2023-11-14",
    weights: [
      { by: ada, day: "2023-11-14", grams: 4300 },
      { by: ben, day: "2023-10-02", grams: 4100 },
      { by: ben, day: "2023-11-14", grams: 4350 },
    ],
  });
  return [
    ada.sees(
      control("status", "Weight now").textContent,
      "4.35 kg 0.25 kg more than on October 2, 2023",
    ),
    ada.sees(control("img", "Curve of 3 weights", curve).count, 1),
  ];
});

export const example =
  test("without a weight, the curve is an example", (t) => {
    const ada = t.owner("Ada");
    const curve = Curve({ today: "2023-11-14", weights: [] });
    return [
      ada.lacks(control("status", "Weight now", curve)),
      ada.sees(control("img", "Curve of 10 weights", curve).count, 1),
    ];
  });

export const odd = test("a weight that cannot be right is not stored", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.weigh, undefined).refused("handler"),
    ada.sends(page.join, { name: "Ada" }),
    ada.fills(field("Kilograms"), "435"),
    ada.sends(page.weigh, undefined).refused("handler"),
    ada.fills(field("Kilograms"), "heavy"),
    ada.sends(page.weigh, undefined).refused("handler"),
    // The form keeps what was typed.
    ada.presses(control("form", "Add a weight")),
    ada.sees(field("Kilograms").value, "heavy"),
    ada.fills(field("Kilograms"), "4.35"),
    ada.fills(field("Day of the weight"), "2023-11-15"),
    ada.sends(page.weigh, undefined).refused("handler"),
    ada.fills(field("Day of the weight"), "0023-11-14"),
    ada.sends(page.weigh, undefined).refused("handler"),
    // Only a program sends a day that does not exist.
    ada.fills(field("Day of the weight"), "2023-02-30"),
    ada.sends(page.weigh, undefined).refused("handler"),
    ada.fills(field("Day of the weight"), "2023-11-14"),
    ada.sends(page.weigh, undefined),
    ada.presses(control("form", "Add a weight")),
    ada.sees(field("Kilograms").value, ""),
    ada.sends(page.weigh, undefined),
    ada.sees(page.weights, [{ grams: 4350 }]),
  ];
});

export const vaccinations = test("the latest visit has the next date", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.fills(field("Day of the visit"), "2022-11-20"),
    ada.fills(field("What for"), "Yearly check"),
    ada.fills(field("Vaccination"), "Rabies"),
    ada.fills(field("Next vaccination"), "2023-11-20"),
    ada.sends(page.addVisit, undefined),
    ada.presses(control("form", "Add a visit")),
    ada.sees(field("Vaccination").value, ""),
    ada.sees(page.vaccinations, "Rabies in 6 days"),
    wait({ days: 7 }),
    ada.sees(page.vaccinations, "Rabies 1 day late"),
    ada.fills(field("Vaccination"), "rabies "),
    ada.fills(field("Next vaccination"), "2024-11-21"),
    ada.sends(page.addVisit, undefined),
    ada.sees(page.vaccinations, ""),
    ada.sees(page.visits, [{ next: "2023-11-20" }, {
      day: "2023-11-21",
      vaccine: "rabies",
      next: "2024-11-21",
    }]),
    // Without the new visit, the old date counts again.
    ada.sends(
      page.removeVisit,
      ({ read }) => ({ visit: read(page.visits)[1] }),
    ),
    ada.sees(page.vaccinations, "Rabies 1 day late"),
  ];
});

export const visits = test("a visit that makes no sense is not stored", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.addVisit, undefined),
    ada.fills(field("Next vaccination"), "2024-11-14"),
    ada.sends(page.addVisit, undefined).refused("handler"),
    ada.fills(field("What for"), "Yearly check"),
    ada.sends(page.addVisit, undefined).refused("handler"),
    ada.fills(field("Vaccination"), "Rabies"),
    ada.fills(field("Next vaccination"), "2023-11-14"),
    ada.sends(page.addVisit, undefined).refused("handler"),
    ada.fills(field("Next vaccination"), "soon"),
    ada.sends(page.addVisit, undefined).refused("handler"),
    // While somebody types a day, the field sends "".
    ada.fills(field("Next vaccination"), ""),
    ada.sees(field("Next vaccination").value, "soon"),
    ada.presses(button("No next vaccination")),
    ada.sees(field("Next vaccination").value, ""),
    ada.lacks(button("No next vaccination")),
    ada.fills(field("Day of the visit"), "2023-11-15"),
    ada.sends(page.addVisit, undefined).refused("handler"),
    ada.sees(page.visits, []),
  ];
});

export const sheet = test("the sheet takes short lines only", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.addLine, { part: "food", text: "Half a can" })
      .refused("handler"),
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.addLine, { part: "food", text: "  " }).refused("handler"),
    ada.sends(page.addLine, { part: "places", text: "Cans: left cupboard" }),
    ada.sees(page.lines, [{ part: "places", text: "Cans: left cupboard" }]),
  ];
});

export const reader = test("a reader sees all and changes nothing", (t) => {
  const ada = t.owner("Ada");
  const kim = t.reader("Kim");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.presses(button("I fed the cat")),
    kim.sees(page.answer, "Yes"),
    kim.lacks(button("I fed the cat again")),
    kim.lacks(button("More: the meal from today at 5:13 PM")),
    kim.sends(page.join, { name: "Kim" }).refused("role"),
    kim.sends(page.feed, undefined).refused("handler"),
    kim.sends(
      page.removeFeeding,
      ({ read }) => ({ feeding: read(page.feedings)[0] }),
    ).refused("handler"),
  ];
});

export const left = test("the meals of somebody who left stay", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = OurCat({});
  return [
    ben.sends(page.feed, undefined).refused("handler"),
    ben.sends(page.join, { name: "Bne" }),
    ben.sends(page.feed, undefined),
    ben.sends(page.leave, undefined),
    ada.sees(page.given, [{ who: "Somebody who left" }]),
    ben.lacks(button("I fed the cat again")),
    ben.sends(page.join, { name: "Ben" }),
    ada.sees(page.given, [{ who: "Ben" }]),
    ada.sends(
      page.removePerson,
      ({ read }) => ({ person: read(page.people)[0] }),
    ),
    ada.sees(page.people, []),
    ben.sends(page.setCat, { name: "Rex" }).refused("handler"),
  ];
});

export const old = test("a new meal takes the place of the oldest one", (t) => {
  const ada = t.owner("Ada");
  const page = Full({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.fill, { count: 100 }),
    ada.sees(page.ages, (ages) => ages.length === 100),
    ada.sends(page.feed, undefined),
    // The meal from 50 days ago is gone, and the one after it is the first.
    ada.sees(page.ages, (ages) => ages.length === 100),
    ada.sees(page.ages, (ages) => ages[99] - ages[0] === 99 * 43200),
  ];
});

export const name = test("the name of the cat can change", (t) => {
  const ada = t.owner("Ada");
  const page = OurCat({});
  return [
    ada.sends(page.join, { name: "Ada" }),
    ada.sends(page.setCat, { name: " Olga " }),
    ada.sees(page.cat, "Olga"),
    ada.sends(page.setCat, { name: " " }).refused("handler"),
    ada.sees(page.cat, "Olga"),
  ];
});

export const profiles = test("a meal has the name from a profile", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const profile = Profile({});
  const page = OurCat({ profile });
  return [
    ada.sends(profile.rename, { displayName: "Ada" }),
    ada.sends(page.join, {}),
    ada.presses(button("I fed the cat", page)),
    ada.sends(profile.rename, { displayName: "Ada B." }),
    ben.sees(page.given, [{ who: "Ada B." }]),
    // The profile becomes private. The others see the name on joining, and the
    // page still opens for its person.
    ada.sends(profile.hide, undefined),
    ben.sees(page.given, [{ who: "Ada" }]),
    ada.fills(field("Kilograms", page), "4.35"),
    ada.presses(button("Save weight", page)),
    ada.presses(button("More: the weight of 2023-11-14", page)),
    ada.presses(button("Remove the weight of 2023-11-14", page)),
    ada.presses(button("More: the meal from today at 5:13 PM", page)),
    ada.presses(button("Remove this meal", page)),
    ada.presses(button("I fed the cat", page)),
    ben.sees(page.answer, "Yes"),
    wait({ hours: 12 }),
    ada.presses(button("I fed the cat", page)),
    ben.sees(page.answer, "Yes"),
  ];
});
