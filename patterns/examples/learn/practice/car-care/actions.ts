/** What the page stores, and the handlers that change it. */

import {
  decode,
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";
import {
  dateOf,
  type Reading,
  readKm,
  type Service,
  type StartingReadings,
  type StartingServices,
  type Vehicle,
} from "./care.ts";

/** What `undo` needs to know about the service that was done last. */
type Entry = { service: Service; day: string; at: number };

export interface State {
  readings: Default<Reading[], StartingReadings>;
  services: Default<Service[], StartingServices>;
  last?: Entry;

  // What this tab shows, and what it has typed.
  vehicle: PerSession<Default<Vehicle, "Car">>;
  selected: PerSession<Service | undefined>;

  /**
   * What the date field shows: the day from when the service was selected. A day
   * that comes back into the field while somebody types would make it begin the
   * year again.
   */
  shownDay: PerSession<Default<string, "">>;
  asking: PerSession<Default<boolean, false>>;
  typed: PerSession<Default<string, "">>;
}

export const show = handler<{ vehicle: Vehicle }, State>(({ vehicle }, s) => {
  s.vehicle = vehicle;
  s.selected = undefined;
  s.typed = "";
});

export const typeKm = handler<{ value: string }, State>((e, s) => {
  s.typed = e.value;
});

/**
 * Stores what the odometer shows today. `utcDay` is the day in UTC. In the
 * evening in America, it is the next day already.
 */
export const read = handler<{ correct: boolean }, State>(
  ({ correct }, s, { utcDay }) => {
    const typed = readKm(s.typed);
    // The second of two quick presses finds the field empty.
    if (typed.kind === "nothing") return;
    if (typed.kind === "problem") throw new Error("Type whole kilometers.");
    const last = s.readings.findLast((row) => row.vehicle === s.vehicle);
    if (last !== undefined && typed.km < last.km) {
      if (!correct) throw new Error("This is less than the last reading.");
      // An odometer does not run backwards, so the higher readings are wrong.
      for (const row of s.readings.filter((row) => row.vehicle === s.vehicle)) {
        if (row.km > typed.km) s.readings.remove(row);
      }
    }
    s.readings.push({
      vehicle: s.vehicle,
      km: typed.km,
      day: dateOf(utcDay).toString(),
    });
    // Nobody types a second reading at once, so the field can wait for the
    // server. `garden-year` empties its form in the browser.
    s.typed = "";
  },
);

/** What the odometer of this vehicle showed last. */
function kmOf(readings: readonly Reading[], vehicle: Vehicle): number {
  return readings.findLast((row) => row.vehicle === vehicle)?.km ?? 0;
}

/** The service starts again with today and with the last reading. */
export const finish = handler<{ service: Service }, State>(
  ({ service }, s, { utcDay }) => {
    const day = dateOf(utcDay).toString();
    const at = kmOf(s.readings, service.vehicle);
    // A second press would make `undo` forget the day before.
    if (service.day === day && service.at === at) return;
    s.last = { service, day: service.day, at: service.at };
    service.day = day;
    service.at = at;
    // The date field would still show the day before.
    if (s.selected === service) s.selected = undefined;
  },
);

export const undo = handler<void, State>((_, s) => {
  const last = s.last;
  if (last === undefined) return;
  last.service.day = last.day;
  last.service.at = last.at;
  if (s.selected === last.service) s.selected = undefined;
  s.last = undefined;
});

export const select = handler<{ service: Service | undefined }, State>(
  ({ service }, s) => {
    s.selected = service;
    s.shownDay = service?.day ?? "";
    s.asking = false;
  },
);

/** While a person types the year 2027, the field sends the years 2, 20 and 202. */
export const setDay = handler<{ service: Service; value: string }, State>(
  ({ service, value }, _, { utcDay }) => {
    // It sends "" while the day does not exist yet.
    if (value === "") return;
    const day = decode<Temporal.PlainDate>(value);
    if (day.status !== "fulfilled") throw new Error("Enter a date.");
    if (day.value.year < 1000) return;
    // In Sydney, the next day has begun for half of the day in UTC.
    if (Temporal.PlainDate.compare(day.value, dateOf(utcDay + 1)) > 0) {
      throw new Error("This day is still to come.");
    }
    service.day = day.value.toString();
  },
);

export const setAt = handler<{ service: Service; value: string }, State>(
  ({ service, value }) => {
    const typed = readKm(value);
    if (typed.kind !== "amount") throw new Error("Type whole kilometers.");
    service.at = typed.km;
  },
);

/** An empty field takes the limit away, as long as the other one is there. */
export const setMonths = handler<{ service: Service; value: string }, State>(
  ({ service, value }) => {
    if (value.trim() === "") {
      if (service.km === undefined) throw new Error("Keep one of the limits.");
      service.months = undefined;
      return;
    }
    const months = Number(value);
    if (!Number.isInteger(months) || months < 1 || months > 240) {
      throw new Error("Enter 1 to 240 months.");
    }
    service.months = months;
  },
);

export const setEvery = handler<{ service: Service; value: string }, State>(
  ({ service, value }) => {
    const typed = readKm(value);
    if (typed.kind === "nothing") {
      if (service.months === undefined) {
        throw new Error("Keep one of the limits.");
      }
      service.km = undefined;
      return;
    }
    if (typed.kind !== "amount" || typed.km === 0) {
      throw new Error("Type whole kilometers, more than zero.");
    }
    service.km = typed.km;
  },
);

export const add = handler<{ name: string }, State>(
  ({ name }, s, { utcDay }) => {
    if (name.trim() === "") throw new Error("Name the service.");
    // The page computes with each service, and its work has a limit.
    const count = s.services.filter((row) => row.vehicle === s.vehicle).length;
    if (count >= 20) throw new Error("A vehicle has space for 20 services.");
    const day = dateOf(utcDay).toString();
    s.services.push({
      vehicle: s.vehicle,
      name: name.trim(),
      months: 12,
      day,
      at: kmOf(s.readings, s.vehicle),
    });
    s.selected = s.services.at(-1);
    s.shownDay = day;
    s.asking = false;
  },
);

export const ask = handler<{ asking: boolean }, State>(({ asking }, s) => {
  s.asking = asking;
});

export const remove = handler<{ service: Service }, State>(
  ({ service }, s) => {
    if (s.last !== undefined && s.last.service === service) s.last = undefined;
    s.selected = undefined;
    s.asking = false;
    s.services.remove(service);
  },
);
