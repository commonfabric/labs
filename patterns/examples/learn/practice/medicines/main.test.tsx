/** Marks doses, moves the clock past the end of a day, and edits the list. */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import Medicines from "./main.tsx";

export const starts = test("shows today's doses on a new page", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({});
  return [
    ada.sees(box.doses, [
      { name: "Iron", time: "Morning" },
      { name: "Allergy tablets", time: "Morning" },
      { name: "Vitamin D", time: "Noon" },
      { name: "Iron", time: "Evening" },
      { name: "Magnesium", time: "Bedtime" },
    ]),
    ada.sees(box.summary, "0 of 5 taken"),
    ada.sees(box.low, ["Iron: 4 more days"]),
    ada.presses(button("Change Vitamin D")),
    ada.fills(field("Strength"), "800 IU"),
    // What somebody has changed is no longer an example.
    ada.presses(button("Remove the examples")),
    ada.sees(box.medicines, [{ name: "Vitamin D", strength: "800 IU" }]),
    ada.lacks(button("Remove the examples")),
  ];
});

export const marks = test("marks a dose and takes that back", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({
    medicines: [{
      name: "Ibuprofen",
      strength: "400 mg",
      morning: true,
      noon: false,
      evening: true,
      bedtime: false,
      each: 1,
      left: 14,
    }],
  });
  return [
    // Fourteen are exactly enough for a week.
    ada.sees(box.low, []),
    ada.presses(control("checkbox", "Ibuprofen, Morning")),
    ada.sees(box.summary, "1 of 2 taken"),
    ada.sees(box.medicines, [{ left: 13 }]),
    ada.sees(box.low, ["Ibuprofen: 6 more days"]),
    ada.presses(control("checkbox", "Ibuprofen, Morning")),
    ada.sees(box.summary, "0 of 2 taken"),
    ada.sees(box.medicines, [{ left: 14 }]),
    ada.sees(box.low, []),
  ];
});

export const twice = test("counts two quick presses once", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({
    medicines: [{
      name: "Ibuprofen",
      strength: "400 mg",
      morning: true,
      noon: false,
      evening: false,
      bedtime: false,
      each: 2,
      left: 3,
    }],
  });
  return [
    ada.sends(box.mark, ({ read }) => ({
      medicine: read(box.medicines)[0],
      time: "Morning",
      day: read(box.now).day,
      taken: true,
    })),
    ada.sends(box.mark, ({ read }) => ({
      medicine: read(box.medicines)[0],
      time: "Morning",
      day: read(box.now).day,
      taken: true,
    })),
    ada.sees(box.summary, "All taken for today"),
    ada.sees(box.medicines, [{ left: 1 }]),
    ada.sees(box.low, ["Ibuprofen: less than a day"]),
  ];
});

export const recount = test("keeps a count from after the mark", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({
    medicines: [{
      name: "Ibuprofen",
      strength: "400 mg",
      morning: true,
      noon: false,
      evening: false,
      bedtime: false,
      each: 1,
      left: 9,
    }],
  });
  return [
    ada.presses(control("checkbox", "Ibuprofen, Morning")),
    ada.presses(button("Change Ibuprofen")),
    // The dose was marked as one tablet, so one comes back.
    ada.fills(field("How many each time"), "2"),
    ada.presses(control("checkbox", "Ibuprofen, Morning")),
    ada.sees(box.medicines, [{ left: 9 }]),
    ada.presses(control("checkbox", "Ibuprofen, Morning")),
    ada.sees(box.medicines, [{ left: 7 }]),
    // Nine are in the box now. The mark was wrong, but the count is right.
    ada.fills(field("How many are left"), "9"),
    ada.presses(control("checkbox", "Ibuprofen, Morning")),
    ada.sees(box.medicines, [{ left: 9 }]),
  ];
});

export const empty = test("does not count below zero", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({
    medicines: [{
      name: "Ibuprofen",
      strength: "400 mg",
      morning: true,
      noon: false,
      evening: false,
      bedtime: false,
      each: 2,
      left: 1,
    }],
  });
  return [
    ada.presses(control("checkbox", "Ibuprofen, Morning")),
    ada.sees(box.medicines, [{ left: 0 }]),
    ada.sees(box.low, ["Ibuprofen: none left"]),
    // Only one was there, so only one comes back.
    ada.presses(control("checkbox", "Ibuprofen, Morning")),
    ada.sees(box.medicines, [{ left: 1 }]),
  ];
});

// Tests begin on November 14, 2023, at 22:13 in UTC. In New York it is 17:13.
export const nextDay = test("begins a new day at four in the morning", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({});
  return [
    ada.sees(box.now, { day: 19675, time: "Evening" }),
    // In UTC, the next day begins now.
    wait({ hours: 2 }),
    ada.sees(box.now, { day: 19675, time: "Evening" }),
    wait({ hours: 8 }),
    // It is 3:13, and somebody goes to bed late.
    ada.presses(control("checkbox", "Magnesium, Bedtime")),
    ada.sees(box.now, { day: 19675, time: "Bedtime" }),
    ada.sees(box.summary, "1 of 5 taken"),
    wait({ hours: 1 }),
    ada.sees(box.now, { day: 19676, time: "Morning" }),
    ada.sees(box.summary, "0 of 5 taken"),
    // A page that has not changed yet still sends the day that it shows.
    ada.sends(box.mark, ({ read }) => ({
      medicine: read(box.medicines)[0],
      time: "Evening",
      day: 19675,
      taken: true,
    })),
    ada.sees(box.summary, "0 of 5 taken"),
    ada.sees(box.medicines, [{ left: 8 }, {}, {}, { left: 44 }]),
    wait({ days: 1 }),
    ada.sends(box.mark, ({ read }) => ({
      medicine: read(box.medicines)[0],
      time: "Evening",
      day: 19675,
      taken: false,
    })).refused("handler"),
  ];
});

export const clocks = test("is right when the clocks change", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({});
  return [
    // On March 10, 2024, the clocks go from two to three.
    wait({ days: 116, hours: 9 }),
    ada.sees(box.now, { day: 19791, time: "Bedtime" }),
    wait({ hours: 1 }),
    ada.sees(box.now, { day: 19792, time: "Morning" }),
    // On November 3, they go back from two to one. It is 3:13 then.
    wait({ days: 238 }),
    ada.sees(box.now, { day: 20029, time: "Bedtime" }),
    wait({ hours: 1 }),
    ada.sees(box.now, { day: 20030, time: "Morning" }),
  ];
});

export const south = test("is right when the clocks change in Sydney", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({});
  return [
    ada.fills(control("combobox", "Where you are"), "Australia/Sydney"),
    // On April 7, 2024, the clocks go from three to two. It is 3:13 then.
    wait({ days: 143, hours: 19 }),
    ada.sees(box.now, { day: 19819, time: "Bedtime" }),
    wait({ hours: 1 }),
    ada.sees(box.now, { day: 19820, time: "Morning" }),
    // On October 6, they go from two to three.
    wait({ days: 181, hours: 22 }),
    ada.sees(box.now, { day: 20001, time: "Bedtime" }),
    wait({ hours: 1 }),
    ada.sees(box.now, { day: 20002, time: "Morning" }),
  ];
});

export const moves = test("uses the clock of another place", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({});
  return [
    ada.presses(control("checkbox", "Iron, Morning")),
    ada.fills(control("combobox", "Where you are"), "Australia/Sydney"),
    ada.sees(box.now, { day: 19676, time: "Morning" }),
    ada.sees(box.summary, "0 of 5 taken"),
    // In UTC this day has not begun.
    ada.presses(control("checkbox", "Iron, Morning")),
    ada.sees(box.summary, "1 of 5 taken"),
    // A page that failed for a stored zone could not be repaired.
    ada.sends(box.move, { zone: "Nowhere/Town" }).refused("handler"),
    ada.sees(box.now, { day: 19676, time: "Morning" }),
    ada.fills(control("combobox", "Where you are"), "America/New_York"),
    ada.sees(box.summary, "1 of 5 taken"),
    // In Nepal it is 3:58, and the next quarter of an hour begins at four.
    ada.fills(control("combobox", "Where you are"), "Asia/Kathmandu"),
    ada.sees(box.now, { day: 19675, time: "Bedtime" }),
    wait({ minutes: 15 }),
    ada.sees(box.now, { day: 19676, time: "Morning" }),
  ];
});

export const adds = test("adds a medicine by its name", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({ medicines: [] });
  return [
    ada.sees(box.summary, "Nothing is planned for today"),
    ada.sends(box.add, { name: " " }).refused("handler"),
    ada.fills(field("Name of a new medicine"), " Zinc "),
    ada.presses(field("Name of a new medicine")),
    ada.sees(box.doses, [{ name: "Zinc", time: "Morning" }]),
    // Nobody has counted it, so there is no warning.
    ada.sees(box.low, []),
    ada.presses(control("checkbox", "Zinc, Morning")),
    ada.sends(box.change, ({ read }) => ({
      medicine: read(box.medicines)[0],
      left: "a few",
    })).refused("handler"),
    ada.fills(field("How many are left"), "0"),
    ada.sees(box.low, ["Zinc: none left"]),
    ada.fills(field("How many are left"), ""),
    ada.sees(box.low, []),
    ada.sends(box.change, ({ read }) => ({
      medicine: read(box.medicines)[0],
      each: "0",
    })).refused("handler"),
    ada.fills(field("How many each time"), "0.5"),
    ada.sees(box.medicines, [{ name: "Zinc", each: 0.5, left: undefined }]),
    // The dose of this morning stays when its time changes.
    ada.presses(button("Planned: Morning")),
    ada.presses(button("Planned: Bedtime")),
    ada.sees(box.summary, "1 of 2 taken"),
    ada.presses(button("Done")),
    ada.lacks(field("How many are left")),
  ];
});

export const removes = test("removes a medicine and brings it back", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({});
  return [
    ada.presses(control("checkbox", "Iron, Morning")),
    ada.presses(button("Change Iron")),
    ada.presses(button("Remove Iron")),
    ada.sees(box.summary, "0 of 3 taken"),
    ada.sees(box.low, []),
    ada.presses(button("Undo")),
    ada.sees(box.summary, "1 of 5 taken"),
    ada.sees(box.low, ["Iron: 4 more days"]),
    ada.presses(button("Change Iron")),
    ada.presses(button("Remove Iron")),
    ada.presses(button("Change Magnesium")),
    ada.presses(button("Remove Magnesium")),
    // Only the last one comes back.
    ada.presses(button("Undo")),
    ada.lacks(button("Undo")),
    ada.sees(box.medicines, [
      { name: "Allergy tablets" },
      { name: "Vitamin D" },
      { name: "Magnesium" },
    ]),
    ada.presses(button("Change Magnesium")),
    ada.presses(button("Remove Magnesium")),
    ada.presses(button("Delete for good")),
    ada.sees(box.medicines, [
      { name: "Allergy tablets" },
      { name: "Vitamin D" },
    ]),
    ada.lacks(button("Undo")),
  ];
});

export const full = test("holds thirty medicines and stays open", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({ medicines: [] });
  return [
    ada.sends(box.add, { name: "Medicine 1" }),
    ada.sends(box.add, { name: "Medicine 2" }),
    ada.sends(box.add, { name: "Medicine 3" }),
    ada.sends(box.add, { name: "Medicine 4" }),
    ada.sends(box.add, { name: "Medicine 5" }),
    ada.sends(box.add, { name: "Medicine 6" }),
    ada.sends(box.add, { name: "Medicine 7" }),
    ada.sends(box.add, { name: "Medicine 8" }),
    ada.sends(box.add, { name: "Medicine 9" }),
    ada.sends(box.add, { name: "Medicine 10" }),
    ada.sends(box.add, { name: "Medicine 11" }),
    ada.sends(box.add, { name: "Medicine 12" }),
    ada.sends(box.add, { name: "Medicine 13" }),
    ada.sends(box.add, { name: "Medicine 14" }),
    ada.sends(box.add, { name: "Medicine 15" }),
    ada.sends(box.add, { name: "Medicine 16" }),
    ada.sends(box.add, { name: "Medicine 17" }),
    ada.sends(box.add, { name: "Medicine 18" }),
    ada.sends(box.add, { name: "Medicine 19" }),
    ada.sends(box.add, { name: "Medicine 20" }),
    ada.sends(box.add, { name: "Medicine 21" }),
    ada.sends(box.add, { name: "Medicine 22" }),
    ada.sends(box.add, { name: "Medicine 23" }),
    ada.sends(box.add, { name: "Medicine 24" }),
    ada.sends(box.add, { name: "Medicine 25" }),
    ada.sends(box.add, { name: "Medicine 26" }),
    ada.sends(box.add, { name: "Medicine 27" }),
    ada.sends(box.add, { name: "Medicine 28" }),
    ada.sends(box.add, { name: "Medicine 29" }),
    ada.sends(box.add, { name: "Medicine 30" }),
    ada.sends(box.add, { name: "One more" }).refused("handler"),
    ada.presses(button("Change Medicine 30")),
    ada.presses(button("Remove Medicine 30")),
  ];
});

export const strange = test("marks only a whole day", (t) => {
  const ada = t.owner("Ada");
  const box = Medicines({});
  return [
    // The clock of a test starts on day 19675. This would be between two days.
    ada.sends(box.mark, ({ read }) => ({
      medicine: read(box.medicines)[0],
      time: "Morning",
      day: read(box.now).day - 0.5,
      taken: true,
    })).refused("handler"),
    ada.sees(box.summary, "0 of 5 taken"),
  ];
});
