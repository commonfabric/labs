/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The laundry room as one line of text, for somebody who lives in a terminal.
 *
 * `laundry.sh` prints `line` and keeps it up to date. Like Zofia's screen this
 * pattern keeps no bookings and reads a laundry board that it is connected to.
 */

import {
  handler,
  type InstanceRef,
  pattern,
  type PatternState,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";

import type { Laundry } from "./laundry.ts";

interface State {
  laundry?: InstanceRef<Laundry>;
}

const connect = handler<{ laundry: InstanceRef<Laundry> }, State>(
  ({ laundry }, state) => {
    state.laundry = laundry;
  },
);

/** Finishes today's wash, whatever its time and machine. */
const done = handler<void, State>((_, { laundry }) => {
  if (laundry === undefined) throw new Error("Not connected to a laundry.");
  const wash = laundry.bookings.washes.find((w) =>
    w.flat === laundry.myFlat && w.ahead === 0
  );
  if (wash === undefined) throw new Error("You have no wash today.");
  laundry.finish({ day: wash.day, part: wash.part, machine: wash.machine });
});

function dayName(day: number, today: number): string {
  return day === today
    ? "today"
    : day === today + 1
    ? "tomorrow"
    : ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"].at((day + 3) % 7) ??
      "";
}

export const LaundryForLena = pattern((state: PatternState<State>) => {
  const { laundry } = state;

  const machines = laundry === undefined
    ? ""
    : laundry.room.machines.map((m) =>
      `${m.name}: ${
        m.load === 0
          ? "empty"
          : laundry.room.flats.find((f) => f.number === m.load)?.name ??
            "in use"
      }`
    ).join(", ");
  const wash = laundry === undefined || laundry.myFlat === 0
    ? undefined
    : laundry.bookings.washes.find((w) => w.flat === laundry.myFlat);
  const open = laundry === undefined
    ? undefined
    : laundry.calendar.places.find((p) => p.flat === 0);
  const line = laundry === undefined
    ? "Not connected to a laundry."
    : `${machines} | you: ${
      laundry.me.waiting
        ? `waiting at flat ${laundry.me.flat}`
        : laundry.myFlat === 0
        ? "no flat yet"
        : wash === undefined
        ? "nothing booked"
        : `${
          dayName(wash.day, laundry.today)
        } ${wash.from}-${wash.until}, washer ${wash.machine}`
    } | next free: ${
      open === undefined
        ? "none this week"
        : `${dayName(open.day, laundry.today)} ${open.from}-${open.until}`
    }`;

  return {
    connect: connect(state),
    done: done(state),
    line,
    [TITLE]: "Laundry line",
    [UI]: <pre>{line}</pre>,
  };
});

export default LaundryForLena;
