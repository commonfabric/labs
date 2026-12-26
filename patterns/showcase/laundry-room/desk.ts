/** What the laundry board stores, and what neighbors can do with it. */

import {
  handler,
  type PerSession,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import {
  check,
  falls,
  holds,
  own,
  type Place,
  release,
  reopen,
  sweep,
} from "./bookings.ts";
import { home, type House } from "./flats.ts";

export interface State extends House {
  /**
   * The booking this tab is moving to another place. Only the board's own view
   * writes it: a verb that wrote to a tab's state could not be used by a button
   * in another view.
   */
  held?: PerSession<Place>;
}

export const book = handler<Place, State>(
  ({ day, part, machine }, state, { issuer, utcDay }) => {
    const flat = home(state, issuer);
    sweep(state, utcDay);
    check(state, { day, part, machine }, utcDay);
    reopen(state, { day, part, machine });
    state.bookings.push({ flat, machine, day, part, weekly: false });
  },
);

export const finish = handler<Place, State>(
  ({ day, part, machine }, state, { issuer, utcDay }) => {
    const flat = home(state, issuer);
    sweep(state, utcDay);
    release(state, flat, { day, part, machine }, utcDay);
    if (day === utcDay) state.finished.push({ flat, day, part, machine });
    const drum = state.machines.find((m) => m.number === machine);
    if (drum !== undefined && drum.load === flat && day === utcDay) {
      drum.load = 0;
    }
  },
);

export const move = handler<{ from: Place; to: Place }, State>(
  ({ from, to }, state, { issuer, utcDay }) => {
    const flat = home(state, issuer);
    release(state, flat, from, utcDay);
    check(state, to, utcDay);
    const { day, part, machine } = to;
    reopen(state, { day, part, machine });
    state.bookings.push({ flat, machine, day, part, weekly: false });
  },
);

/** Turns a single booking into a weekly one, or back. */
export const repeat = handler<{ place: Place; weekly: boolean }, State>(
  ({ place, weekly }, state, { issuer, utcDay }) => {
    const booking = own(state, home(state, issuer), place, utcDay);
    if (
      weekly &&
      state.bookings.some((b) =>
        b !== booking && b.weekly && b.machine === place.machine &&
        b.part === place.part && (b.day - place.day) % 7 === 0
      )
    ) throw new Error("A neighbor has that time every week.");
    booking.day = place.day;
    booking.weekly = weekly;
  },
);

/**
 * Records laundry going into a machine or coming out of it. A booking for today
 * is enough for a washer that still shows somebody else's wash, because people
 * forget to say that they took theirs out.
 */
export const load = handler<{ machine: number; inside: boolean }, State>(
  ({ machine, inside }, state, { issuer, utcDay }) => {
    const flat = home(state, issuer);
    const drum = state.machines.find((m) => m.number === machine);
    if (drum === undefined) throw new Error("There is no such machine.");
    if (!inside) {
      if (drum.load === flat) drum.load = 0;
    } else {
      if (drum.dryer === true && drum.load !== 0 && drum.load !== flat) {
        throw new Error("Somebody is drying already.");
      }
      if (
        drum.dryer !== true &&
        !state.bookings.some((b) =>
          b.flat === flat && b.machine === machine && falls(b, utcDay)
        )
      ) throw new Error("Book this machine for today first.");
      drum.load = flat;
    }
  },
);

export const pickUp = handler<Place, Pick<State, "held">>(
  ({ day, part, machine }, state) => {
    state.held = { day, part, machine };
  },
);

/** Answers a press on a free place, which may be the end of a move. */
export const take = handler<Place, State>(
  ({ day, part, machine }, state, { issuer, utcDay }) => {
    const flat = home(state, issuer);
    sweep(state, utcDay);
    if (state.held !== undefined && holds(state, flat, state.held, utcDay)) {
      release(state, flat, state.held, utcDay);
    }
    check(state, { day, part, machine }, utcDay);
    reopen(state, { day, part, machine });
    state.bookings.push({ flat, machine, day, part, weekly: false });
    state.held = undefined;
  },
);

export const putBack = handler<void, Pick<State, "held">>((_, state) => {
  state.held = undefined;
});

/** Puts a dryer into the laundry room. */
export const addDryer = handler<RequiresOwner<void>, Pick<State, "machines">>(
  (_, state) => {
    if (state.machines.some((m) => m.dryer === true)) {
      throw new Error("There is a dryer already.");
    }
    state.machines.push({
      number: state.machines.length + 1,
      name: "Dryer",
      load: 0,
      dryer: true,
    });
  },
);
