/// <reference path="../../../runtime/core/compiler/rendered-controls.d.ts" />

/** Checks habit validation, daily toggles and rendered streaks at the test clock's UTC day. */

import {
  button,
  control,
  field,
  test,
  wait,
} from "@commonfabric/pattern-language/test";

import Tracker from "./main.tsx";

/** Creating, deleting and toggling respect defaults and missing names. */
export const basics =
  test("validates additions and updates today's log", (t) => {
    const p = t.owner("Ada");
    const app = Tracker({});
    return [
      p.sees(app.habits, []),
      p.sees(app.logs, []),
      p.sees(app.todayDate, "2023-11-14"),
      p.sends(app.addHabit, { name: "Exercise", icon: "🏃" }),
      p.sees(app.habits, [{ name: "Exercise", icon: "🏃", color: "#3b82f6" }]),
      p.sends(app.addHabit, { name: "   ", icon: "❌" }),
      p.sees(app.habits, (rows) => rows.length === 1),
      p.sends(app.addHabit, { name: "Meditate", icon: "" }),
      p.sees(app.habits, [{ name: "Exercise" }, {
        name: "Meditate",
        icon: "✓",
      }]),
      p.sends(app.toggleHabit, { habitName: "Exercise" }),
      p.sees(app.logs, [{
        habitName: "Exercise",
        completed: true,
        date: "2023-11-14",
      }]),
      p.sends(app.toggleHabit, { habitName: "NonExistent" }),
      p.sees(app.logs, (rows) => rows.length === 1),
      p.sends(app.toggleHabit, { habitName: "Exercise" }),
      p.sees(app.logs, [{ habitName: "Exercise", completed: false }]),
      p.sends(app.addHabit, { name: "Read", icon: "📚" }),
      p.sees(app.habits, [{}, {}, { name: "Read" }]),
      p.sends(app.deleteHabit, {
        habit: { name: "Read", icon: "📚", color: "#3b82f6" },
      }),
      p.sees(app.habits, [{ name: "Exercise" }, { name: "Meditate" }]),
      p.sends(app.deleteHabit, {
        habit: { name: "NonExistent", icon: "?", color: "#000" },
      }),
      p.sees(app.habits, (rows) => rows.length === 2),
      p.sees(app.summary, "🏃 Exercise, ✓ Meditate"),
    ];
  });

/** An incomplete today leaves yesterday's run intact until the next toggle. */
export const cards =
  test("tracks the visible week and uses each card's buttons", (t) => {
    const p = t.owner("Ada");
    const app = Tracker({
      habits: [{ name: "Exercise", icon: "🏃", color: "#3b82f6" }, {
        name: "Meditate",
        icon: "✓",
        color: "#3b82f6",
      }],
      logs: [
        { habitName: "Exercise", date: "2023-11-13", completed: true },
        { habitName: "Exercise", date: "2023-11-12", completed: true },
        { habitName: "Exercise", date: "2023-11-11", completed: false },
        { habitName: "Exercise", date: "2023-11-10", completed: true },
      ],
    });
    return [
      p.sees(app.todayDate, "2023-11-14"),
      p.sees(app.logs, [{ date: "2023-11-13" }, {}, {}, {}]),
      p.sees(control("status", "Exercise").textContent, "Streak: 2 days"),
      p.sees(button("Toggle Exercise").textContent, "○"),
      p.sees(control("status", "Meditate").textContent, "Streak: 0 days"),
      p.sees(control("cell", "Exercise 2023-11-13").textContent, "13"),
      p.sees(
        control("cell", "Exercise 2023-11-13").style.backgroundColor,
        "#3b82f6",
      ),
      p.sees(control("cell", "Exercise 2023-11-14").textContent, "14"),
      p.sees(
        control("cell", "Exercise 2023-11-14").style.backgroundColor,
        "var(--cf-theme-color-surface-tertiary)",
      ),
      p.presses(button("Toggle Exercise")),
      p.sees(control("status", "Exercise").textContent, "Streak: 3 days"),
      p.sees(button("Toggle Exercise").textContent, "✓"),
      p.sees(
        control("cell", "Exercise 2023-11-14").style.backgroundColor,
        "#3b82f6",
      ),
      p.sees(button("Remove Exercise").textContent, "×"),
      p.presses(button("Remove Exercise")),
      p.sees(app.habits, [{ name: "Meditate", icon: "✓", color: "#3b82f6" }]),
      p.lacks(control("group", "Exercise")),
      p.sees(control("status", "Meditate").textContent, "Streak: 0 days"),
      p.sees(button("Remove Meditate").textContent, "×"),
      p.presses(button("Remove Meditate")),
      p.sees(app.habits, []),
      p.sees(control("p", "").textContent, "No habits yet. Add one below!"),
      p.presses(button("Add Habit")),
      p.sees(app.habits, []),
      p.sees(control("p", "").textContent, "No habits yet. Add one below!"),
      p.sees(field("Icon").style, "width:60px"),
      p.fills(field("Icon"), "💧"),
      p.fills(field("New habit name..."), "Hydrate"),
      p.presses(button("Add Habit")),
      p.sees(app.habits, [{ name: "Hydrate", icon: "💧" }]),
      p.sees(control("status", "Hydrate").textContent, "Streak: 0 days"),
      p.sees(control("p", "").count, 0),
    ];
  });

/** A new UTC day moves the completed cell and keeps the streak alive. */
export const rollover = test("advances the week across midnight", (t) => {
  const p = t.owner("Ada");
  const app = Tracker({ habits: [{ name: "Read" }] });
  return [
    p.sees(app.habits, [{ name: "Read", icon: "✓", color: "#3b82f6" }]),
    p.presses(button("Toggle Read")),
    wait({ days: 1 }),
    p.sees(app.todayDate, "2023-11-15"),
    p.sees(button("Toggle Read").textContent, "○"),
    p.sees(control("cell", "Read 2023-11-14").style.backgroundColor, "#3b82f6"),
    p.sees(control("status", "Read").textContent, "Streak: 1 days"),
    p.presses(button("Toggle Read")),
    p.sees(control("status", "Read").textContent, "Streak: 2 days"),
  ];
});
