/** A separate holder uses the tracker's actual toggle on a retained log. */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
} from "@commonfabric/pattern-language";

import { addHabit, type HabitLog, type Input, toggleHabit } from "./main.tsx";

interface Selection {
  log: HabitLog;
}

type State = Input & { selection: PerSession<Default<Selection[], []>> };

const hold = handler<void, State>((_, s) => {
  for (const row of s.selection.slice()) s.selection.remove(row);
  for (const log of s.logs.slice(0, 1)) s.selection.push({ log });
});

const remove = handler<void, State>((_, s) => {
  for (const row of s.selection.slice()) {
    if (s.logs.includes(row.log)) s.logs.remove(row.log);
    s.selection.remove(row);
  }
});

/** Projects both the current list and the independently retained reference. */
export default pattern((s: PatternState<State>) => {
  const held = s.selection.at(0);
  return {
    add: addHabit(s),
    toggle: toggleHabit(s),
    hold: hold(s),
    remove: remove(s),
    matches: held !== undefined && held.log === s.logs.at(0),
    name: held === undefined ? undefined : held.log.habitName,
    completed: held === undefined ? undefined : held.log.completed,
    current: s.logs.map((l) => l.completed),
  };
});
