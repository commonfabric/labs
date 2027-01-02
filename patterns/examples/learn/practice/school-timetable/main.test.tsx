/** Looks at a school week, packs the bag, and changes lessons and days. */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";
import Timetable from "./main.tsx";

// Tests begin on Tuesday, November 14, 2023, at 22:13 in UTC. In New York it is
// 17:13, and school is out. This Tuesday is day 19675.
export const starts = test("shows the next lesson and its bag", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sees(page.board, "Next: Math. Tomorrow, Wednesday, at 08:00"),
    ada.sees(page.packFor, "tomorrow, Wednesday"),
    ada.sees(page.bag, [
      { name: "Lunch box", packed: false },
      { name: "Water bottle", packed: false },
      { name: "Paint shirt", packed: false },
    ]),
    ada.sees(page.week, [
      "Math, Reading, Sports, Sports, History",
      "Reading, Math, Music, Spanish, Science",
      "Math, Reading, Science, History, Art, Art",
      "Science, Math, Reading, Sports, Spanish",
      "Reading, Math, Music, Spanish, History",
    ]),
  ];
});

export const packs = test("keeps the check marks until school begins", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const page = Timetable({});
  return [
    ada.presses(control("checkbox", "Lunch box")),
    ben.presses(control("checkbox", "Paint shirt")),
    ada.sees(page.bag, [{ packed: true }, { packed: false }, { packed: true }]),
    ada.sees(page.packed, 2),
    ada.presses(control("checkbox", "Lunch box")),
    ada.sees(page.bag, [{ packed: false }, {}, { packed: true }]),
    // It is 7:58 on Wednesday, and the bag is at the door.
    wait({ hours: 14, minutes: 45 }),
    ada.sees(page.board, "Next: Math. Today at 08:00"),
    ada.sees(page.packFor, "today, Wednesday"),
    ada.sees(page.bag, [{ packed: false }, {}, { packed: true }]),
    wait({ minutes: 5 }),
    ada.sees(page.board, "Now: Math. Until 08:45, then Reading at 08:50"),
    ada.sees(page.packFor, "tomorrow, Thursday"),
    ada.sees(page.bag, [
      { name: "Lunch box", packed: false },
      { name: "Water bottle", packed: false },
      { name: "Sports shoes", packed: false },
    ]),
    // A page that has not changed yet still sends the day that it shows.
    ben.sends(page.pack, ({ read }) => ({
      thing: read(page.things)[0],
      day: 19676,
      packed: true,
    })).refused("handler"),
    // The same things are needed again a week later, and not checked.
    wait({ days: 6, hours: 23 }),
    ada.sees(page.packFor, "today, Wednesday"),
    ada.sees(page.bag, [{ packed: false }, {}, {
      name: "Paint shirt",
      packed: false,
    }]),
    ada.sees(page.packed, 0),
  ];
});

export const breaks = test("knows a break and the last lesson", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    // It is 8:45 on Wednesday, and then 13:45 and 13:50.
    wait({ hours: 15, minutes: 32 }),
    ada.sees(page.board, "Next: Reading. Today at 08:50"),
    wait({ hours: 5 }),
    ada.sees(page.board, "Now: Art. Until 13:50, then school is out"),
    wait({ minutes: 5 }),
    ada.sees(page.board, "Next: Science. Tomorrow, Thursday, at 08:00"),
  ];
});

export const swims = test("packs for swimming instead of music", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[2],
      day: 19678,
      subject: "Swimming",
      once: true,
    })),
    ada.sees(page.coming, ["Friday, November 17: Swimming instead of Music"]),
    ada.sees(button("Friday 09:55, Swimming").disabled, false),
    // It is Thursday evening.
    wait({ days: 2 }),
    ada.sees(page.bag, [
      { name: "Lunch box" },
      { name: "Water bottle" },
      { name: "Swimsuit" },
      { name: "Towel" },
    ]),
    // The week after has music again.
    ada.presses(button("Week after")),
    ada.presses(button("Friday 09:55, Music")),
    ada.presses(button("This week")),
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[2],
      day: 19678,
      subject: "Music",
      once: true,
    })),
    ada.sees(page.changes, []),
    ada.sees(page.bag, [{}, {}, { name: "Recorder" }]),
  ];
});

export const settles = test("forgets a change that became usual", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[2],
      day: 19678,
      subject: "Swimming",
      once: true,
    })),
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[0],
      day: 19678,
      subject: "",
      once: true,
    })),
    ada.sees(page.coming, [
      "Friday, November 17: Swimming instead of Music",
      "Friday, November 17: No lesson instead of Reading",
    ]),
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[2],
      day: 19685,
      subject: "Swimming",
      once: false,
    })),
    ada.sees(page.coming, [
      "Friday, November 17: No lesson instead of Reading",
    ]),
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[0],
      day: 19678,
      subject: "",
      once: false,
    })),
    ada.sees(page.coming, []),
  ];
});

export const rests = test("skips a day without school", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sends(page.setDaysOff, { days: [19678], off: true }),
    // The second of two quick presses.
    ada.sends(page.setDaysOff, { days: [19678], off: true }),
    ada.sees(page.coming, ["Friday, November 17: No school"]),
    ada.sends(page.setNote, ({ read }) => ({
      change: read(page.changes)[0],
      note: " Training day ",
    })),
    ada.sees(page.coming, ["Friday, November 17: No school, Training day"]),
    // It is Thursday evening.
    wait({ days: 2 }),
    ada.sees(page.board, "Next: Math. Monday, November 20, at 08:00"),
    ada.sees(page.bag, [{}, {}, { name: "Sports shoes" }]),
    ada.sends(page.setDaysOff, { days: [19678], off: false }),
    ada.sees(page.packFor, "tomorrow, Friday"),
    ada.sees(page.coming, []),
  ];
});

export const vacation = test("finds the day after a vacation", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sends(page.setDaysOff, {
      days: [19681, 19682, 19683, 19684, 19685],
      off: true,
    }),
    // It is Friday evening, and then Saturday, when the page turns.
    wait({ days: 3 }),
    ada.sees(page.packFor, "Monday, November 27"),
    wait({ days: 1 }),
    ada.sees(page.week, ["", "", "", "", ""]),
    // A vacation that is over goes away with the next change.
    wait({ days: 21 }),
    ada.sends(page.setDaysOff, { days: [19706], off: true }),
    ada.sees(page.changes, [{ day: 19706 }]),
  ];
});

export const summer = test("opens before a vacation of six weeks", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sends(page.setDaysOff, {
      days: [19681, 19682, 19683, 19684, 19685],
      off: true,
    }),
    ada.sends(page.setDaysOff, {
      days: [19688, 19689, 19690, 19691, 19692],
      off: true,
    }),
    ada.sends(page.setDaysOff, {
      days: [19695, 19696, 19697, 19698, 19699],
      off: true,
    }),
    ada.sends(page.setDaysOff, {
      days: [19702, 19703, 19704, 19705, 19706],
      off: true,
    }),
    ada.sends(page.setDaysOff, {
      days: [19709, 19710, 19711, 19712, 19713],
      off: true,
    }),
    ada.sends(page.setDaysOff, {
      days: [19716, 19717, 19718, 19719, 19720],
      off: true,
    }),
    wait({ days: 3 }),
    ada.sees(page.board, "Next: Math. Monday, January 1, at 08:00"),
    ada.presses(button("Week after")),
    ada.presses(button("Monday, November 20")),
  ];
});

export const changes = test("changes a lesson of every week", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[0],
      day: 19676,
      subject: " Chess ",
      once: false,
    })),
    ada.sees(page.board, "Next: Chess. Tomorrow, Wednesday, at 08:00"),
    ada.lacks(button("Start with an empty week")),
    ada.sends(page.addThing, { name: "Chess board", subject: "Chess" }),
    ada.sees(page.bag, [{}, {}, {}, { name: "Chess board" }]),
    // The same name again is the same subject.
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[5],
      day: 19675,
      subject: "chess",
      once: false,
    })),
    ada.sees(page.subjects, (subjects) => subjects.length === 10),
    // A subject with a typing mistake goes away, and the others stay.
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[5],
      day: 19675,
      subject: "Ches",
      once: false,
    })),
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[5],
      day: 19675,
      subject: "chess",
      once: false,
    })),
    ada.sees(page.subjects, (subjects) => subjects.length === 11),
    ada.sends(page.tidySubjects, undefined),
    ada.sees(page.subjects, (subjects) => subjects.length === 10),
    ada.presses(button("Week after")),
    ada.presses(button("Wednesday 08:00, Chess")),
    ada.presses(button("Tuesday 13:05, Chess")),
  ];
});

export const letter = test("asks for a letter on one day only", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.fills(field("One more thing"), " Signed letter "),
    ada.presses(field("One more thing")),
    ada.presses(control("checkbox", "Signed letter")),
    ada.sees(page.bag, [{}, {}, {}, { name: "Signed letter", packed: true }]),
    ada.presses(button("Every day")),
    ada.fills(field("One more thing"), "Key"),
    ada.presses(field("One more thing")),
    wait({ days: 1 }),
    // Wednesday is not over yet. Its letter goes away with a later change.
    ada.sees(page.things, (things) => things.length === 9),
    ada.sees(page.bag, [
      { name: "Lunch box" },
      { name: "Water bottle" },
      { name: "Sports shoes" },
      { name: "Key" },
    ]),
    ada.presses(button("Remove a thing")),
    ada.presses(button("Remove Lunch box")),
    // The buttons go away with the thing, so a double click takes only one.
    ada.lacks(button("Remove Water bottle")),
    ada.sees(page.bag, [
      { name: "Water bottle" },
      { name: "Sports shoes" },
      { name: "Key" },
    ]),
    wait({ days: 1 }),
    ada.sends(page.addThing, { name: "Map" }),
    ada.sees(
      page.things,
      (things) => !things.some((thing) => thing.name === "Signed letter"),
    ),
  ];
});

export const clears = test("starts with an empty week", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[0],
      day: 19677,
      subject: "",
      once: true,
    })),
    ada.presses(button("Start with an empty week")),
    ada.sees(page.changes, []),
    ada.sees(page.week, ["", "", "", "", ""]),
    ada.sees(page.board, "No lessons. Nothing is planned"),
    ada.sees(page.bag, []),
    ada.presses(button("Monday 08:00, free")),
  ];
});

export const clocks = test("uses the clock of the school", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sees(page.clock, { day: 19675, time: "17:10" }),
    // In UTC the next day has begun, and in New York it has not.
    wait({ hours: 2 }),
    ada.sees(page.clock, { day: 19675, time: "19:10" }),
    ada.sends(page.move, { zone: "Australia/Sydney" }),
    ada.sees(page.clock, { day: 19676, time: "11:10" }),
    ada.sees(page.board, "Now: History. Until 11:30, then Art at 12:15"),
    // A page that failed for a stored zone could not be repaired.
    ada.sends(page.move, { zone: "Nowhere/Town" }).refused("handler"),
    ada.sends(page.move, { zone: "America/New_York" }),
    // The clocks went one hour ahead on March 10. This is Monday, March 11.
    wait({ days: 117, hours: 11, minutes: 50 }),
    ada.sees(page.clock, { time: "08:00" }),
    ada.sees(page.board, "Now: Math. Until 08:45, then Reading at 08:50"),
  ];
});

export const times = test("follows other times and one more lesson", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    ada.sends(page.setTime, ({ read }) => ({
      period: read(page.periods)[0],
      from: "07:30",
    })),
    ada.sees(page.board, "Next: Math. Tomorrow, Wednesday, at 07:30"),
    // A time field sends this while somebody types.
    ada.sends(page.setTime, ({ read }) => ({
      period: read(page.periods)[0],
      from: "",
    })),
    ada.sends(page.setTime, ({ read }) => ({
      period: read(page.periods)[0],
      from: "25:00",
    })).refused("handler"),
    ada.sends(page.addPeriod, undefined),
    ada.presses(button("Monday 13:55, free")),
    // A trip on one date is a lesson too.
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[6],
      day: 19678,
      subject: "Trip",
      once: true,
    })),
    ada.sends(page.removePeriod, ({ read }) => ({
      period: read(page.periods)[6],
    })).refused("handler"),
    ada.presses(button("Friday 13:55, Trip")),
    wait({ days: 4 }),
    ada.sends(page.removePeriod, ({ read }) => ({
      period: read(page.periods)[6],
    })),
    ada.lacks(button("Monday 13:55, free")),
    ada.sees(page.changes, []),
    // The first line has lessons in it.
    ada.sends(page.removePeriod, ({ read }) => ({
      period: read(page.periods)[0],
    })).refused("handler"),
  ];
});

export const visitor = test("lets a reader look and not change", (t) => {
  const ada = t.owner("Ada");
  const cleo = t.reader("Cleo");
  const page = Timetable({});
  return [
    cleo.sees(button("Monday 08:00, Math").disabled, true),
    cleo.lacks(button("Start with an empty week")),
    cleo.lacks(field("One more thing")),
    cleo.presses(button("Week after")),
    cleo.sends(page.addThing, { name: "Frog" }).refused("role"),
    ada.sees(page.bag, [{}, {}, {}]),
  ];
});

export const strange = test("refuses what no button sends", (t) => {
  const ada = t.owner("Ada");
  const page = Timetable({});
  return [
    // Between two days, on a Saturday, and a long time ago.
    ada.sends(page.setDaysOff, { days: [19677.5], off: true })
      .refused("handler"),
    ada.sends(page.setDaysOff, { days: [19679], off: true }).refused("handler"),
    ada.sends(page.setDaysOff, { days: [4], off: true }).refused("handler"),
    ada.sends(page.pack, ({ read }) => ({
      thing: read(page.things)[0],
      day: 29676,
      packed: true,
    })).refused("handler"),
    ada.sends(page.addThing, { name: " " }).refused("handler"),
    ada.sends(page.addThing, { name: "Frog", subject: "Frogs" })
      .refused("handler"),
    ada.sends(page.setLesson, ({ read }) => ({
      period: read(page.periods)[0],
      day: 19676,
      subject: "A subject with a very long name",
      once: false,
    })).refused("handler"),
    ada.sees(page.changes, []),
    ada.sees(page.bag, [{}, {}, {}]),
  ];
});
