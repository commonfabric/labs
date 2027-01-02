/** Plans, ticks, moves and removes tasks, with all parts of the day in view. */

import {
  button,
  control,
  field,
  test,
} from "@commonfabric/pattern-language/test";
import DayPlan from "./main.tsx";

export const plans = test("adds a task under each heading", (t) => {
  const ada = t.owner("Ada");
  const day = DayPlan({ tasks: [] });
  return [
    ada.fills(field("One more for: Evening"), " Cook soup "),
    ada.presses(field("One more for: Evening")),
    ada.fills(field("One more for: Morning"), "Call the dentist"),
    ada.presses(field("One more for: Morning")),
    ada.fills(field("One more for: Afternoon"), "Mend the wheel"),
    ada.presses(field("One more for: Afternoon")),
    ada.sees(day.tasks, [
      { name: "Cook soup", part: "Evening", done: false },
      { name: "Call the dentist", part: "Morning", done: false },
      { name: "Mend the wheel", part: "Afternoon", done: false },
    ]),
    // Each list is on the page, so each task has its box.
    ada.presses(control("checkbox", "Cook soup")),
    ada.presses(control("checkbox", "Call the dentist")),
    ada.presses(control("checkbox", "Mend the wheel")),
    ada.sees(day.done, 3),
    ada.presses(button("Clear what is done")),
    ada.sees(day.tasks, []),
  ];
});

export const moves = test("moves a task to another part of the day", (t) => {
  const ada = t.owner("Ada");
  const day = DayPlan({
    tasks: [
      { name: "Cook soup", part: "Evening", done: false },
      { name: "Call the dentist", part: "Morning", done: true },
    ],
  });
  return [
    ada.lacks(button("Remove Cook soup")),
    // The second press of a double click does not close the row.
    ada.presses(button("Change Cook soup")),
    ada.presses(button("Change Cook soup")),
    ada.lacks(button("Move to Evening: Cook soup")),
    ada.presses(button("Close Cook soup")),
    ada.lacks(button("Remove Cook soup")),
    ada.presses(button("Change Cook soup")),
    ada.presses(button("Move to Afternoon: Cook soup")),
    ada.sees(day.tasks, [
      { name: "Cook soup", part: "Afternoon", done: false },
      { name: "Call the dentist", part: "Morning", done: true },
    ]),
    // The row closes when the task has moved, and it can move again.
    ada.lacks(button("Remove Cook soup")),
    ada.presses(button("Change Cook soup")),
    ada.presses(button("Move to Morning: Cook soup")),
    ada.sees(day.tasks, [
      { name: "Cook soup", part: "Morning", done: false },
      { name: "Call the dentist", part: "Morning", done: true },
    ]),
    ada.presses(button("Change Cook soup")),
    ada.presses(button("Remove Cook soup")),
    ada.sees(day.tasks, [{ name: "Call the dentist", part: "Morning" }]),
  ];
});

export const refuses = test("refuses a blank and a very long task", (t) => {
  const ada = t.owner("Ada");
  const day = DayPlan({});
  return [
    ada.sees(day.done, 1),
    ada.sends(day.add, { name: " ", part: "Morning" }).refused("handler"),
    ada.sends(day.add, {
      name:
        "Buy flour, butter, sugar and eggs for the cake, Buy flour, butter, sugar and eggs for the cake, Buy flour, butter, sugar and eggs for the cake, Buy flour, butter, sugar and eggs for the cake, Buy flour, butter, sugar and eggs for the cake,",
      part: "Morning",
    })
      .refused("handler"),
    ada.sees(day.tasks, (tasks) => tasks.length === 6),
  ];
});

export const together = test("two people move the same task", (t) => {
  const ada = t.owner("Ada");
  const ben = t.writer("Ben");
  const day = DayPlan({
    tasks: [{ name: "Cook soup", part: "Evening", done: false }],
  });
  return [
    ada.sends(day.move, ({ read }) => ({
      task: read(day.tasks)[0],
      part: "Morning" as const,
    })),
    ben.sends(day.move, ({ read }) => ({
      task: read(day.tasks)[0],
      part: "Morning" as const,
    })),
    ada.sees(day.tasks, [{ name: "Cook soup", part: "Morning" }]),
  ];
});
