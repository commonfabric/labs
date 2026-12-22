/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/** Tracks daily completions with one seven-day strip per shared habit. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  UI,
} from "@commonfabric/pattern-language";

/** A recurring activity and its card colors. */
export interface Habit {
  name: string;
  icon?: string;
  color?: string;
}

/** Each toggle updates the same row for the habit and UTC date. */
export interface HabitLog {
  habitName: string;
  date: string;
  completed: boolean;
}

/** Shared habits and logs with session-local drafts. */
export type Input = {
  habits: Default<Habit[], []>;
  logs: Default<HabitLog[], []>;
  draft: PerSession<Default<string, "">>;
  icon: PerSession<Default<string, "✓">>;
};

function date(day: number): string {
  return new Date(day * 86400000).toISOString().slice(0, 10);
}

const editName = handler<{ value: string }, Input>((e, s) => {
  s.draft = e.value;
});
const editIcon = handler<{ value: string }, Input>((e, s) => {
  s.icon = e.value;
});

/** Trims names and resets only the name after a successful addition. */
export const addHabit = handler<{ name: string; icon: string }, Input>(
  (e, s) => {
    const name = e.name.trim();
    if (name === "") return;
    s.habits.push({ name, icon: e.icon || "✓", color: "#3b82f6" });
    s.draft = "";
  },
);

/** Removes the first matching habit while preserving its history. */
export const deleteHabit = handler<
  { habit: { name: string; icon: string; color: string } },
  Input
>(({ habit }, s) => {
  const row = s.habits.find((h) => h.name === habit.name);
  if (row !== undefined) s.habits.remove(row);
});

/** Preserves the identity of an existing log for other holders. */
export const toggleHabit = handler<{ habitName: string }, Input>(
  ({ habitName }, s, { utcDay }) => {
    if (!s.habits.some((h) => h.name === habitName)) return;
    const today = date(utcDay);
    const row = s.logs.find((l) =>
      l.habitName === habitName && l.date === today
    );
    if (row !== undefined) row.completed = !row.completed;
    else s.logs.push({ habitName, date: today, completed: true });
  },
);

/** Counts consecutive days through yesterday even if today is incomplete. */
export default pattern((s: PatternState<Input>, { utcDay }) => {
  const todayDate = date(utcDay);
  const add = addHabit(s);
  const toggle = toggleHabit(s);
  const remove = deleteHabit(s);
  return {
    name: "Habit Tracker",
    habits: s.habits.map((h) => ({
      name: h.name,
      icon: h.icon ?? "✓",
      color: h.color ?? "#3b82f6",
    })),
    logs: s.logs.map((l) => ({
      habitName: l.habitName,
      date: l.date,
      completed: l.completed,
    })),
    todayDate,
    summary: s.habits.map((h) => `${h.icon ?? "✓"} ${h.name}`).join(", "),
    addHabit: add,
    deleteHabit: remove,
    toggleHabit: toggle,
    [UI]: (
      <section style="display:grid;gap:1rem;padding:1rem">
        <h2>Habits ({s.habits.length})</h2>
        <span>{todayDate}</span>
        {s.habits.map((h) => {
          const days = s.logs.filter((l) =>
            l.habitName === h.name && l.completed
          ).map((l) => l.date);
          const past = days.filter((d) => d < todayDate).toSorted()
            .toReversed();
          const done = days.includes(todayDate);
          const streak = past.reduce((n, d) =>
            n < 364 && d === date(utcDay - n - 1) ? n + 1 : n, 0) +
            (done ? 1 : 0);
          return (
            <cf-card role="group" aria-label={h.name}>
              <div style="display:flex;align-items:center;gap:0.5rem">
                <span style="font-size:1.5rem">{h.icon ?? "✓"}</span>
                <div style="flex:1">
                  {h.name || "(unnamed)"}
                  <span role="status" aria-label={h.name}>
                    Streak: {streak} days
                  </span>
                </div>
                <button
                  type="button"
                  aria-label={`Toggle ${h.name}`}
                  onClick={() =>
                    toggle({ habitName: h.name })}
                >
                  {done ? "✓" : "○"}
                </button>
                <button
                  type="button"
                  aria-label={`Remove ${h.name}`}
                  onClick={() =>
                    remove({
                      habit: {
                        name: h.name,
                        icon: h.icon ?? "✓",
                        color: h.color ?? "#3b82f6",
                      },
                    })}
                >
                  ×
                </button>
              </div>
              <div style="display:flex;gap:4px;margin-top:0.5rem">
                {[6, 5, 4, 3, 2, 1, 0].map((i) => {
                  const day = date(utcDay - i);
                  const completed = days.includes(day);
                  return (
                    <span
                      role="cell"
                      aria-label={`${h.name} ${day}`}
                      style={{
                        width: "24px",
                        height: "24px",
                        borderRadius: "4px",
                        backgroundColor: completed
                          ? (h.color ?? "#3b82f6")
                          : "var(--cf-theme-color-surface-tertiary)",
                        display: "grid",
                        placeItems: "center",
                        fontSize: "0.625rem",
                        color: completed
                          ? "white"
                          : "var(--cf-theme-color-text-tertiary)",
                      }}
                    >
                      {day.slice(-2)}
                    </span>
                  );
                })}
              </div>
            </cf-card>
          );
        })}
        {s.habits.length === 0 && <p>No habits yet. Add one below!</p>}
        <div style="display:flex;gap:0.5rem">
          <cf-input
            aria-label="Icon"
            placeholder="Icon"
            value={s.icon}
            oncf-input={editIcon(s)}
            style="width:60px"
          />
          <cf-input
            aria-label="New habit name..."
            placeholder="New habit name..."
            value={s.draft}
            oncf-input={editName(s)}
            style="flex:1"
          />
          <button
            type="button"
            onClick={() => add({ name: s.draft, icon: s.icon })}
          >
            Add Habit
          </button>
        </div>
      </section>
    ),
  };
});
