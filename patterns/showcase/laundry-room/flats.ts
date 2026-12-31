/**
 * Who lives in which flat.
 *
 * The server knows who sent an event, so a neighbor never picks a name. They
 * say once which flat is theirs, and act for that flat from then on.
 */

import {
  type Default,
  handler,
  type InstanceRef,
  type PatternState,
  type Principal,
  type RequiresOwner,
  type Wish,
} from "@commonfabric/pattern-language";

import type { Board } from "./bookings.ts";
import { nameIn, type ProfileView, type Resident } from "./people.ts";

export interface House extends Board {
  /** The profile that the viewer's own home offers. */
  profile?: Wish<InstanceRef<ProfileView>, "home", "profile">;
  residents: Default<Resident[], []>;
}

/** The sender's flat. Nobody acts for a flat that they only name. */
export function home(state: PatternState<House>, sender: Principal): number {
  const me = state.residents.find((r) => r.principal === sender);
  if (me === undefined) throw new Error("Say which flat is yours first.");
  if (me.waiting === true) {
    throw new Error("Somebody in your flat has to let you in first.");
  }
  return me.flat;
}

/** Clears the bookings and the laundry of a flat that nobody lives in now. */
function empty(state: PatternState<House>, flat: number): void {
  for (const b of state.bookings.filter((b) => b.flat === flat)) {
    state.bookings.remove(b);
  }
  for (const f of state.finished.filter((f) => f.flat === flat)) {
    state.finished.remove(f);
  }
  for (const m of state.machines.filter((m) => m.load === flat)) m.load = 0;
}

/** Takes the example neighbor out of a flat that a person moves into. */
function clearExample(state: PatternState<House>, flat: number): void {
  const door = state.flats.find((f) => f.number === flat);
  if (door === undefined || door.name === "") return;
  door.name = "";
  empty(state, flat);
}

/**
 * Says which flat is the sender's. The first person in a flat is in at once,
 * and the next one waits for somebody who lives there. Settling in the same
 * flat again takes over a new profile.
 */
export const settle = handler<{ flat: number }, House>(
  ({ flat }, state, { issuer }) => {
    if (!state.flats.some((f) => f.number === flat)) {
      throw new Error("There is no such flat.");
    }
    const me = state.residents.find((r) => r.principal === issuer);
    if (me !== undefined && me.waiting !== true && me.flat !== flat) {
      throw new Error("Move out of your flat first.");
    }
    const lived = me !== undefined && me.waiting !== true;
    if (me !== undefined) state.residents.remove(me);
    const waiting = !lived &&
      state.residents.some((r) => r.flat === flat && r.waiting !== true);
    if (!waiting) clearExample(state, flat);
    const name = nameIn(state.profile, issuer);
    state.residents.push({
      principal: issuer,
      flat,
      name: name === "" ? `Flat ${flat}` : name,
      profile: name === "" ? undefined : state.profile,
      waiting: waiting ? true : undefined,
    });
  },
);

/** Lets a second person into the sender's flat. */
export const admit = handler<{ person: Resident }, House>(
  ({ person }, state, { issuer }) => {
    if (!state.residents.includes(person)) throw new Error("They have left.");
    if (home(state, issuer) !== person.flat) {
      throw new Error("Only somebody in that flat can let them in.");
    }
    person.waiting = undefined;
  },
);

/**
 * Takes a person out of the building, or off the door of a flat. The bookings
 * stay while somebody else lives in the flat.
 */
function leave(state: PatternState<House>, person: Resident): void {
  const flat = person.flat;
  const waited = person.waiting === true;
  state.residents.remove(person);
  if (
    !waited &&
    !state.residents.some((r) => r.flat === flat && r.waiting !== true)
  ) empty(state, flat);
}

/** Moves the sender out of their flat, or away from the door. */
export const moveOut = handler<void, House>((_, state, { issuer }) => {
  const me = state.residents.find((r) => r.principal === issuer);
  if (me !== undefined) leave(state, me);
});

/** Turns away a person who waits at the sender's door. */
export const turnAway = handler<{ person: Resident }, House>(
  ({ person }, state, { issuer }) => {
    if (!state.residents.includes(person)) return;
    if (
      person.waiting !== true || home(state, issuer) !== person.flat
    ) throw new Error("They live here.");
    leave(state, person);
  },
);

/** Lets the owner of the board free a flat that somebody claimed. */
export const evict = handler<RequiresOwner<{ person: Resident }>, House>(
  ({ person }, state) => {
    if (state.residents.includes(person)) leave(state, person);
  },
);

/** Takes out every example neighbor, so that only people remain. */
export const clearExamples = handler<RequiresOwner<void>, House>(
  (_, state) => {
    for (const door of state.flats.filter((f) => f.name !== "")) {
      empty(state, door.number);
      door.name = "";
    }
  },
);
