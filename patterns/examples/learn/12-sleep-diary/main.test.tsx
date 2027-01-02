/** The clock of a test starts on November 14, 2023, and only `wait` moves it. */

import { button, field, test, wait } from "@commonfabric/pattern-language/test";
import SleepDiary from "./main.tsx";

export const starts = test("shows an example until the first night", (t) => {
  const ada = t.owner("Ada");
  const diary = SleepDiary({});
  return [
    ada.sees(diary.isExample, true),
    ada.sees(diary.count, 27),
    ada.presses(button("Save this night")),
    ada.sees(diary.isExample, false),
    ada.sees(diary.count, 1),
    ada.sees(diary.average, "8 h 0 min"),
  ];
});

export const averages =
  test("averages times on both sides of midnight", (t) => {
    const ada = t.owner("Ada");
    const diary = SleepDiary({});
    return [
      ada.fills(field("Morning"), "2023-11-13"),
      ada.fills(field("Asleep at"), "23:30"),
      ada.fills(field("Awake at"), "06:30"),
      ada.presses(button("Save this night")),
      ada.fills(field("Morning"), "2023-11-14"),
      // A date field sends this while somebody types over a day.
      ada.fills(field("Morning"), ""),
      ada.fills(field("Asleep at"), "00:30"),
      ada.fills(field("Awake at"), "08:30"),
      ada.presses(button("Save this night")),
      ada.sees(diary.asleep, "12:00 AM"),
      ada.sees(diary.awake, "7:30 AM"),
      ada.sees(diary.average, "7 h 30 min"),
    ];
  });

export const corrects = test("corrects and removes a night", (t) => {
  const ada = t.owner("Ada");
  const diary = SleepDiary({});
  return [
    ada.presses(button("Save this night")),
    ada.fills(field("Awake at"), "07:15"),
    ada.presses(button("Correct this night")),
    ada.sees(diary.count, 1),
    ada.sees(diary.average, "8 h 30 min"),
    // Another morning and back, so the times now come from the saved night.
    ada.fills(field("Morning"), "2023-11-13"),
    ada.fills(field("Morning"), "2023-11-14"),
    ada.presses(button("Remove it")),
    ada.sees(diary.isExample, true),
    ada.presses(button("Save this night")),
    ada.sees(diary.average, "8 h 30 min"),
  ];
});

export const refuses = test("refuses a night that cannot be", (t) => {
  const ada = t.owner("Ada");
  const diary = SleepDiary({});
  return [
    ada.fills(field("Asleep at"), ""),
    ada.presses(button("Save this night")).refused("handler"),
    ada.fills(field("Asleep at"), "08:00"),
    ada.presses(button("Save this night")).refused("handler"),
    ada.fills(field("Asleep at"), "23:00"),
    ada.fills(field("Morning"), "2023-11-16"),
    ada.presses(button("Save this night")).refused("handler"),
    ada.fills(field("Morning"), "0023-11-14"),
    ada.presses(button("Save this night")).refused("handler"),
    // The fields send no such texts, but a program can.
    ada.sends(diary.save, {
      morning: "2023-11-14",
      asleep: "98:00",
      awake: "99:99",
    }).refused("handler"),
    ada.sees(diary.isExample, true),
  ];
});

export const otherForm = test("keeps one night for each morning", (t) => {
  const ada = t.owner("Ada");
  const diary = SleepDiary({});
  return [
    ada.sends(diary.save, {
      morning: "20231114",
      asleep: "23:00",
      awake: "06:00",
    }),
    ada.presses(button("Correct this night")),
    ada.sees(diary.count, 1),
    ada.sees(diary.average, "7 h 0 min"),
  ];
});

// In Sydney, people get up on November 15 while it is November 14 in UTC.
export const ahead = test("takes the morning of a place ahead of UTC", (t) => {
  const ada = t.owner("Ada");
  const diary = SleepDiary({});
  return [
    ada.fills(field("Morning"), "2023-11-15"),
    ada.presses(button("Save this night")),
    ada.sees(diary.count, 1),
    // The chart now ends on November 15, so it starts on October 17.
    ada.fills(field("Morning"), "2023-10-17"),
    ada.presses(button("Save this night")),
    ada.sees(diary.count, 2),
    ada.fills(field("Morning"), "2023-10-16"),
    ada.presses(button("Save this night")),
    ada.sees(diary.count, 2),
  ];
});

export const dayShift = test("takes sleep that begins after noon", (t) => {
  const ada = t.owner("Ada");
  const diary = SleepDiary({});
  return [
    ada.fills(field("Asleep at"), "12:30"),
    ada.fills(field("Awake at"), "19:00"),
    ada.presses(button("Save this night")),
    ada.sees(diary.average, "6 h 30 min"),
  ];
});

export const forgets = test("leaves out nights older than a month", (t) => {
  const ada = t.owner("Ada");
  const diary = SleepDiary({});
  return [
    ada.presses(button("Save this night")),
    wait({ days: 29 }),
    ada.sees(diary.count, 1),
    wait({ days: 1 }),
    ada.sees(diary.count, 0),
  ];
});
