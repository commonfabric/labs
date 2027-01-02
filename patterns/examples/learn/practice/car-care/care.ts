/** What is stored, and when something is due: by date or by distance. */

export type Vehicle = "Car" | "Bicycle";

/** Something that is due again after some months, some kilometers, or both. */
export interface Service {
  vehicle: Vehicle;
  name: string;
  months?: number;
  km?: number;

  /** The day it was done last. A starting row can hold only a text. */
  day: string;

  /** What the odometer showed on that day. */
  at: number;
}

/** What the odometer showed on a day. The latest reading is the last row. */
export interface Reading {
  vehicle: Vehicle;
  km: number;
  day: string;
}

export type StartingReadings = [
  { vehicle: "Car"; km: 61240; day: "2026-04-02" },
  { vehicle: "Bicycle"; km: 3120; day: "2026-05-10" },
  { vehicle: "Car"; km: 65980; day: "2026-08-15" },
  { vehicle: "Bicycle"; km: 4460; day: "2026-10-25" },
  { vehicle: "Car"; km: 70310; day: "2026-12-19" },
];

export type StartingServices = [
  {
    vehicle: "Car";
    name: "Oil and filter";
    months: 12;
    km: 15000;
    day: "2026-03-14";
    at: 60600;
  },
  {
    vehicle: "Car";
    name: "Swap front and rear tires";
    km: 10000;
    day: "2026-04-02";
    at: 61240;
  },
  {
    vehicle: "Car";
    name: "Wiper blades";
    months: 12;
    day: "2025-12-05";
    at: 57100;
  },
  {
    vehicle: "Car";
    name: "Brake fluid";
    months: 24;
    day: "2025-02-10";
    at: 47300;
  },
  {
    vehicle: "Car";
    name: "Air filter";
    months: 48;
    km: 30000;
    day: "2025-02-10";
    at: 47300;
  },
  {
    vehicle: "Car";
    name: "Inspection";
    months: 24;
    day: "2025-09-18";
    at: 54400;
  },
  { vehicle: "Bicycle"; name: "Chain"; km: 3000; day: "2025-09-07"; at: 2300 },
  {
    vehicle: "Bicycle";
    name: "Brake pads";
    months: 24;
    km: 2500;
    day: "2026-05-10";
    at: 3120;
  },
  {
    vehicle: "Bicycle";
    name: "Tires";
    months: 60;
    km: 5000;
    day: "2025-04-12";
    at: 600;
  },
  {
    vehicle: "Bicycle";
    name: "Full service";
    months: 12;
    day: "2026-03-28";
    at: 3010;
  },
];

/** The runtime counts days from the start of 1970. This makes one a date. */
export function dateOf(utcDay: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
}

/** The latest reading, and the kilometers of a usual day. */
export interface Odometer {
  km: number;
  day: string;

  /** How many days ago that was. */
  age: number;

  /** Zero as long as nobody can tell. */
  pace: number;
}

/** Compares the last reading with one about a year before, or with the first. */
export function odometerOf(
  readings: Reading[],
  today: Temporal.PlainDate,
): Odometer {
  const last = readings.at(-1);
  if (last === undefined) {
    return { km: 0, day: today.toString(), age: 0, pace: 0 };
  }
  const end = Temporal.PlainDate.from(last.day);
  // To make a date of each text takes much more work than to compare the texts.
  const yearBefore = end.subtract({ days: 365 }).toString();
  const first = readings.findLast((row) => row.day <= yearBefore) ??
    readings.at(0) ?? last;
  const days = Temporal.PlainDate.from(first.day).until(end).days;
  return {
    km: last.km,
    day: last.day,
    age: end.until(today).days,
    // A few days say little. They can be a holiday trip.
    pace: days < 14 ? 0 : (last.km - first.km) / days,
  };
}

/** Whichever comes first. Only the cases with a date have `days`. */
export type Due =
  | { kind: "date"; days: number }
  | { kind: "reached"; over: number }
  | { kind: "pace"; days: number }
  | { kind: "distance"; left: number };

/** The date limit, if there is one. */
export function dueDate(service: Service): Temporal.PlainDate | undefined {
  return service.months === undefined
    ? undefined
    : Temporal.PlainDate.from(service.day).add({ months: service.months });
}

export function dueOf(
  service: Service,
  odometer: Odometer,
  today: Temporal.PlainDate,
): Due {
  const date = dueDate(service);
  const days = date === undefined ? undefined : today.until(date).days;
  if (service.km === undefined) return { kind: "date", days: days ?? 0 };
  const left = service.at + service.km - odometer.km;
  if (days !== undefined && days < 0) return { kind: "date", days };
  if (left <= 0) return { kind: "reached", over: -left };
  // With few kilometers or none, the distance may be years away.
  const driving = odometer.pace > 0
    ? Math.min(9999, Math.ceil(left / odometer.pace))
    : 9999;
  // The kilometers since the last reading count too.
  const arrival = Math.max(0, driving - odometer.age);
  if (days !== undefined && days <= arrival) return { kind: "date", days };
  // Nobody plans ten years ahead. The kilometers say more then.
  return odometer.pace > 0 && arrival < 3650
    ? { kind: "pace", days: arrival }
    : { kind: "distance", left };
}

/** For sorting: the days that are left, as far as anybody can tell. */
export function urgency(due: Due): number {
  switch (due.kind) {
    case "date":
    case "pace":
      return due.days;
    case "reached":
      return 0;
    case "distance":
      return 9999;
  }
}

/** The text of a field whose number can be absent. */
export function numberText(number: number | undefined): string {
  return number === undefined ? "" : String(number);
}

/** Such as "70,310 km". */
export function distance(km: number): string {
  const text = `${km}`;
  return text.length > 3
    ? `${text.slice(0, -3)},${text.slice(-3)} km`
    : `${text} km`;
}

function inDays(days: number): string {
  if (days < 60) return `${days} days`;
  if (days < 700) return `${Math.round(days / 30.4)} months`;
  return `${Math.round(days / 365)} years`;
}

export function dueText(due: Due): string {
  switch (due.kind) {
    case "date":
      if (due.days === -1) return "1 day late";
      if (due.days < 0) return `${inDays(-due.days)} late`;
      if (due.days === 0) return "due today";
      return due.days === 1 ? "due tomorrow" : `due in ${inDays(due.days)}`;
    case "reached":
      return due.over === 0 ? "due now" : `${distance(due.over)} over`;
    case "pace":
      return due.days < 2
        ? "due about now"
        : `due in about ${inDays(due.days)}`;
    case "distance":
      return `due in ${distance(due.left)}`;
  }
}

/** Such as "March 14, 2027". */
export function inWords(date: Temporal.PlainDate): string {
  const names =
    "January February March April May June July August September October November December";
  return `${names.split(" ")[date.month - 1] ?? ""} ${date.day}, ${date.year}`;
}

/** The day that the date limit ends, or an empty text. */
export function dateText(service: Service): string {
  const date = dueDate(service);
  return date === undefined ? "" : inWords(date);
}

/** The reading at which the distance is used up, or an empty text. */
export function kmText({ at, km }: Service): string {
  return km === undefined ? "" : distance(at + km);
}

/** What a typed number of kilometers means. */
export type Typed =
  | { kind: "nothing" }
  | { kind: "amount"; km: number }
  | { kind: "problem" };

/** Reads "70310", "70,310", "70.310" and "70 310". */
export function readKm(text: string): Typed {
  const typed = text.replace("km", "").trim();
  if (typed === "") return { kind: "nothing" };
  const parts = typed.match(/^(\d{1,3})[ ,.](\d{3})$/);
  const digits = parts === null ? typed : `${parts[1]}${parts[2]}`;
  return digits.match(/^\d{1,6}$/) === null
    ? { kind: "problem" }
    : { kind: "amount", km: Number(digits) };
}

/** What the page says below the field for a new reading. */
export function explain(typed: Typed, odometer: Odometer): string {
  const day = inWords(Temporal.PlainDate.from(odometer.day));
  switch (typed.kind) {
    case "nothing":
      return `Last read on ${day}`;
    case "problem":
      return "Type whole kilometers, such as 70310.";
    case "amount":
      if (typed.km < odometer.km) {
        return `That is less than on ${day}. Is one of the two wrong?`;
      }
      return `${distance(typed.km - odometer.km)} since ${day}`;
  }
}

/** How much of the time is used up, from 0 to 1. */
export function dateShare(service: Service, today: Temporal.PlainDate): number {
  const date = dueDate(service);
  if (date === undefined) return 0;
  const done = Temporal.PlainDate.from(service.day);
  return toShare(done.until(today).days, done.until(date).days);
}

/** How much of the distance is used up, from 0 to 1. */
export function kmShare(service: Service, odometer: Odometer): number {
  return toShare(odometer.km - service.at, service.km ?? 0);
}

function toShare(part: number, whole: number): number {
  return whole <= 0 ? 0 : Math.max(0, Math.min(1, part / whole));
}
