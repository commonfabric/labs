/** The laundry board without its view, for the tests of other views. */

import { pattern, type PatternState } from "@commonfabric/pattern-language";

import { nextDay } from "../bookings.ts";
import { book, finish, move, repeat, type State } from "../desk.ts";
import { admit, moveOut, settle } from "../flats.ts";
import { face, household, shownName } from "../people.ts";

export const BoardWithoutView = pattern(
  (state: PatternState<State>, { utcDay: today, viewer }) => {
    const { flats, machines, days, hours, residents, bookings, finished } =
      state;

    const me = residents.find((r) => r.principal === viewer);

    const washes = bookings
      .filter((b) => b.weekly || b.day >= today)
      .map((b) => ({
        flat: b.flat,
        name: household(b.flat, flats, residents),
        machine: b.machine,
        day: nextDay(b, today),
        ahead: nextDay(b, today) - today,
        part: b.part,
        from: hours.find((h) => h.part === b.part)?.from ?? 0,
        until: hours.find((h) => h.part === b.part)?.until ?? 0,
        weekly: b.weekly,
      }))
      .toSorted((a, b) => a.day * 24 + a.from - b.day * 24 - b.from);

    const doneToday = finished.filter((f) => f.day === today).map((f) => ({
      flat: f.flat,
      name: household(f.flat, flats, residents),
      part: f.part,
      machine: f.machine,
    }));

    const places = days.flatMap(({ ahead }) =>
      hours.flatMap(({ part, from, until }) =>
        machines.map((machine) => {
          const wash = washes.find((w) =>
            w.day === today + ahead && w.part === part &&
            w.machine === machine.number
          );
          return {
            day: today + ahead,
            part,
            from,
            until,
            machine: machine.number,
            flat: wash === undefined ? 0 : wash.flat,
            name: wash === undefined ? "" : wash.name,
          };
        })
      )
    );

    return {
      today,
      myFlat: me === undefined || me.waiting === true ? 0 : me.flat,
      me: {
        flat: me === undefined ? 0 : me.flat,
        waiting: me !== undefined && me.waiting === true,
        name: me === undefined ? "" : shownName(me),
        picture: me === undefined ? undefined : face(me),
      },
      bookings: { washes },
      calendar: { places },
      finished: { washes: doneToday },
      settle: settle(state),
      admit: admit(state),
      moveOut: moveOut(state),
      book: book(state),
      finish: finish(state),
      move: move(state),
      repeat: repeat(state),
    };
  },
);
