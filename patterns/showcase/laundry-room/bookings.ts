/**
 * Rows and calendar arithmetic of the laundry board.
 *
 * A day is a UTC day number, as in the pattern context. Day 4 was a Monday.
 * Doors and machines are referred to by the number painted on them, which is
 * what neighbors say to each other and what a starting row can hold.
 */

import type { Default, PatternState } from "@commonfabric/pattern-language";

export type Part = "morning" | "midday" | "afternoon" | "evening";

/** One machine for one part of one day. */
export type Place = { day: number; part: Part; machine: number };

/**
 * A door, with the name of the example neighbor behind it, or "" when real
 * people live there or nobody does. Example neighbors show a new board in use.
 */
export interface Flat {
  number: number;
  name: string;
}

/**
 * `load` is the flat whose laundry is inside, or 0 for an empty drum. Neighbors
 * book the washers. The dryer goes to whoever comes first.
 */
export interface Machine {
  number: number;
  name: string;
  load: number;
  dryer?: boolean;
}

/** The hours that make up one part of the day. */
export interface Hours {
  part: Part;
  from: number;
  until: number;
}

/**
 * A booking belongs to a flat, and whoever lives there may change it. A weekly
 * one returns every seven days, starting on `day`.
 */
export interface Booking {
  flat: number;
  machine: number;
  day: number;
  part: Part;
  weekly: boolean;
}

/** What the building shares: its doors, machines, hours and bookings. */
export interface Board {
  flats: Default<Flat[], [
    { number: 1; name: "Henrik" },
    { number: 2; name: "Amara" },
    { number: 3; name: "Rosa" },
    { number: 4; name: "Ines" },
    { number: 5; name: "Mikkel" },
    { number: 6; name: "Bruno" },
    { number: 7; name: "Sanna" },
    { number: 8; name: "Mirela" },
    { number: 9; name: "Tomek" },
    { number: 10; name: "Aoife" },
    { number: 11; name: "Dragan" },
    { number: 12; name: "Priya" },
    { number: 13; name: "Jonas" },
    { number: 14; name: "Ayşe" },
    { number: 15; name: "Oskar" },
    { number: 16; name: "Noor" },
    { number: 17; name: "Florian" },
    { number: 18; name: "Greta" },
  ]>;

  /** The places that somebody has finished with today. */
  finished: Default<(Place & { flat: number })[], []>;
  machines: Default<Machine[], [
    { number: 1; name: "Washer 1"; load: 4 },
    { number: 2; name: "Washer 2"; load: 0 },
  ]>;
  hours: Default<Hours[], [
    { part: "morning"; from: 7; until: 11 },
    { part: "midday"; from: 11; until: 15 },
    { part: "afternoon"; from: 15; until: 19 },
    { part: "evening"; from: 19; until: 22 },
  ]>;
  days: Default<{ ahead: number }[], [
    { ahead: 0 },
    { ahead: 1 },
    { ahead: 2 },
    { ahead: 3 },
    { ahead: 4 },
    { ahead: 5 },
    { ahead: 6 },
  ]>;

  /** The first bookings are those of the example neighbors. */
  bookings: Default<Booking[], [
    { flat: 4; machine: 1; day: 4; part: "morning"; weekly: true },
    { flat: 1; machine: 2; day: 4; part: "morning"; weekly: true },
    { flat: 8; machine: 2; day: 4; part: "afternoon"; weekly: true },
    { flat: 12; machine: 1; day: 4; part: "evening"; weekly: true },
    { flat: 4; machine: 1; day: 5; part: "morning"; weekly: true },
    { flat: 3; machine: 2; day: 5; part: "morning"; weekly: true },
    { flat: 13; machine: 1; day: 5; part: "afternoon"; weekly: true },
    { flat: 6; machine: 2; day: 5; part: "evening"; weekly: true },
    { flat: 4; machine: 1; day: 6; part: "morning"; weekly: true },
    { flat: 18; machine: 2; day: 6; part: "morning"; weekly: true },
    { flat: 16; machine: 1; day: 6; part: "midday"; weekly: true },
    { flat: 5; machine: 1; day: 6; part: "evening"; weekly: true },
    { flat: 4; machine: 1; day: 7; part: "morning"; weekly: true },
    { flat: 11; machine: 2; day: 7; part: "morning"; weekly: true },
    { flat: 10; machine: 1; day: 7; part: "afternoon"; weekly: true },
    { flat: 7; machine: 2; day: 7; part: "evening"; weekly: true },
    { flat: 4; machine: 1; day: 8; part: "morning"; weekly: true },
    { flat: 14; machine: 2; day: 8; part: "midday"; weekly: true },
    { flat: 17; machine: 2; day: 8; part: "afternoon"; weekly: true },
    { flat: 9; machine: 1; day: 8; part: "evening"; weekly: true },
    { flat: 4; machine: 1; day: 9; part: "morning"; weekly: true },
    { flat: 15; machine: 2; day: 9; part: "morning"; weekly: true },
    { flat: 2; machine: 1; day: 9; part: "midday"; weekly: true },
    { flat: 12; machine: 2; day: 9; part: "afternoon"; weekly: true },
    { flat: 4; machine: 1; day: 10; part: "morning"; weekly: true },
    { flat: 13; machine: 2; day: 10; part: "midday"; weekly: true },
    { flat: 8; machine: 1; day: 10; part: "afternoon"; weekly: true },
    { flat: 16; machine: 2; day: 10; part: "evening"; weekly: true },
  ]>;
}

export function weekday(day: number): string {
  return [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
  ].at((day + 3) % 7) ?? "";
}

/** Formats a day as "22 December". */
export function date(day: number): string {
  const iso = new Date(day * 86400000).toISOString();
  const month = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
  ].at(Number(iso.slice(5, 7)) - 1) ?? "";
  return `${Number(iso.slice(8, 10))} ${month}`;
}

/** Whether the booking holds its machine on the given day. */
export function falls(
  booking: { day: number; weekly: boolean },
  day: number,
): boolean {
  return booking.weekly
    ? day >= booking.day && (day - booking.day) % 7 === 0
    : day === booking.day;
}

/** The first day from today on which a weekly booking falls. */
export function nextDay(
  booking: { day: number; weekly: boolean },
  today: number,
): number {
  if (!booking.weekly || booking.day >= today) return booking.day;
  return today + (7 - (today - booking.day) % 7) % 7;
}

function covers(booking: Booking, place: Place): boolean {
  return booking.machine === place.machine && booking.part === place.part &&
    falls(booking, place.day);
}

/** Refuses a place that is taken or outside the week that the board shows. */
export function check(
  board: PatternState<Board>,
  place: Place,
  today: number,
): void {
  if (
    !Number.isInteger(place.day) || place.day < today || place.day > today + 6
  ) {
    throw new Error("Choose a day in the coming week.");
  }
  if (
    !board.machines.some((m) => m.number === place.machine && m.dryer !== true)
  ) {
    throw new Error("There is no such washer.");
  }
  if (board.bookings.some((b) => covers(b, place))) {
    throw new Error("Somebody has already booked that time.");
  }
}

/** Removes what is left from the days before today. */
export function sweep(board: PatternState<Board>, today: number): void {
  for (const old of board.bookings.filter((b) => !b.weekly && b.day < today)) {
    board.bookings.remove(old);
  }
  for (const old of board.finished.filter((f) => f.day < today)) {
    board.finished.remove(old);
  }
}

/** Forgets that somebody finished at a place, because it is in use again. */
export function reopen(board: PatternState<Board>, place: Place): void {
  const done = board.finished.find((f) =>
    f.day === place.day && f.part === place.part && f.machine === place.machine
  );
  if (done !== undefined) board.finished.remove(done);
}

/**
 * Whether the place is the next one that the booking holds. A change moves the
 * start of a weekly booking, so a change at a later week would drop the weeks
 * before it.
 */
function isNext(booking: Booking, place: Place, today: number): boolean {
  return booking.machine === place.machine && booking.part === place.part &&
    nextDay(booking, today) === place.day;
}

/** Whether the place is the next one that the flat has booked. */
export function holds(
  board: PatternState<Board>,
  flat: number,
  place: Place,
  today: number,
): boolean {
  return board.bookings.some((b) => b.flat === flat && isNext(b, place, today));
}

/** Finds the flat's own booking, so nobody changes a neighbor's. */
export function own(
  board: PatternState<Board>,
  flat: number,
  place: Place,
  today: number,
): Booking {
  const booking = board.bookings.find((b) =>
    b.flat === flat && isNext(b, place, today)
  );
  if (booking === undefined) throw new Error("You have no booking then.");
  return booking;
}

/** Frees the place. A weekly booking returns a week later. */
export function release(
  board: PatternState<Board>,
  flat: number,
  place: Place,
  today: number,
): void {
  const booking = own(board, flat, place, today);
  if (booking.weekly) booking.day = place.day + 7;
  else board.bookings.remove(booking);
}
