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
    ada.presses(button("Remove it")),
    ada.sees(diary.isExample, true),
  ];
});

export const refuses = test("refuses a night that cannot be", (t) => {
  const ada = t.owner("Ada");
  const diary = SleepDiary({});
  return [
    ada.fills(field("Asleep at"), "08:00"),
    ada.presses(button("Save this night")).refused("handler"),
    ada.fills(field("Asleep at"), "23:00"),
    ada.fills(field("Morning"), "2023-11-16"),
    ada.presses(button("Save this night")).refused("handler"),
    ada.sees(diary.isExample, true),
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
