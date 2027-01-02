/** What the page stores, and the handlers that change it. */

import {
  decode,
  type Default,
  handler,
  type PerSession,
  type Principal,
  type RequiresOwner,
} from "@commonfabric/pattern-language";

import type { People, Person } from "../../people.ts";
import { clockIn, dayIn } from "./clock.ts";
import { asFur, type Fur } from "./fur.ts";
import type { Feeding, Line, Part, Visit, Weight } from "./rows.ts";
import { gramsIn } from "./weight.ts";

export interface State extends People {
  cat: Default<string, "Miso">;
  fur: Default<Fur, "ginger">;

  /** How many meals a day, from 1 to 3. */
  meals: Default<number, 2>;

  /** Where the cat lives. The page cannot find this out, so it guesses. */
  zone: Default<string, "America/New_York">;

  feedings: Default<Feeding[], []>;
  weights: Default<Weight[], []>;
  visits: Default<Visit[], []>;
  lines: Default<Line[], []>;

  // The row of each list that shows "Remove" in this tab.
  openMeal: PerSession<Feeding | undefined>;
  openWeight: PerSession<Weight | undefined>;
  openVisit: PerSession<Visit | undefined>;
  openLine: PerSession<Line | undefined>;
  openPerson: PerSession<Person | undefined>;

  // What this tab has typed. Without a day, the forms take today.
  typedKg: PerSession<Default<string, "">>;
  weighedOn: PerSession<string | undefined>;
  reason: PerSession<Default<string, "">>;
  visitedOn: PerSession<string | undefined>;
  vaccine: PerSession<Default<string, "">>;
  next: PerSession<Default<string, "">>;
}

function isIn(people: readonly Person[], issuer: Principal): boolean {
  return people.some((person) => person.principal === issuer);
}

/**
 * Two people can feed the cat at the same moment. The server takes one event
 * after the other and keeps both, so the page shows both names. It would be
 * wrong to refuse the second one: the cat has eaten that food.
 */
export const feed = handler<void, State>((_, s, { issuer, time }) => {
  if (!isIn(s.people, issuer)) throw new Error("Join the page first.");
  // The second of two quick presses is not a second meal.
  const latest = s.feedings.slice(-5);
  if (latest.some((f) => f.by === issuer && time - f.at < 60)) return;
  s.feedings.push({ by: issuer, at: time });
  // Nobody asks who fed the cat last spring.
  const oldest = s.feedings.at(0);
  if (s.feedings.length > 100 && oldest !== undefined) {
    s.feedings.remove(oldest);
  }
});

/**
 * One row of a list at a time shows "Remove". When it goes, the next row moves
 * up under the pointer. That one has no "Remove", so the second press of a
 * double click does not remove it too.
 */
export const openMeal = handler<{ meal: Feeding }, State>(({ meal }, s) => {
  s.openMeal = meal;
});

export const openWeight = handler<{ weight: Weight }, State>(
  ({ weight }, s) => {
    s.openWeight = weight;
  },
);

export const openVisit = handler<{ visit: Visit }, State>(({ visit }, s) => {
  s.openVisit = visit;
});

export const openLine = handler<{ line: Line }, State>(({ line }, s) => {
  s.openLine = line;
});

export const openPerson = handler<{ person: Person }, State>(
  ({ person }, s) => {
    s.openPerson = person;
  },
);

/**
 * Everybody removes only what they entered. `RequiresOwner` lets an owner of
 * the space remove any row. Each kind of row has two handlers of its own, so
 * that no event can bring a row that nothing has checked.
 */
export const removeFeeding = handler<{ feeding: Feeding }, State>(
  ({ feeding }, s, { issuer }) => {
    if (feeding.by !== issuer) throw new Error("Somebody else entered this.");
    s.feedings.remove(feeding);
  },
);

export const removeAnyFeeding = handler<
  RequiresOwner<{ feeding: Feeding }>,
  State
>(({ feeding }, s) => {
  s.feedings.remove(feeding);
});

export const typeKg = handler<{ value: string }, State>((e, s) => {
  s.typedKg = e.value;
});

/** A date field sends "" while the day that somebody types does not exist. */
export const chooseWeighed = handler<{ value: string }, State>((e, s) => {
  if (e.value !== "") s.weighedOn = e.value;
});

/**
 * Whether a text is a day in the form "2027-01-23". A date field sends nothing
 * else, but a program can, and with such a row nobody could open the page.
 */
function isDay(text: string): boolean {
  const day = decode<Temporal.PlainDate>(text);
  // A date field takes "27" as the year 27.
  return day.status === "fulfilled" && day.value.toString() === text &&
    day.value.year >= 1990 && day.value.year < 2100;
}

/**
 * The button sends no values. What the page shows can lack the last key if
 * somebody presses right after typing it, and the fields in `s` have it.
 */
export const weigh = handler<void, State>((_, s, { issuer, time }) => {
  if (!isIn(s.people, issuer)) throw new Error("Join the page first.");
  // The second of two quick presses finds the field empty.
  if (s.typedKg.trim() === "") return;
  const grams = gramsIn(s.typedKg);
  if (grams === undefined) throw new Error("Enter kilograms, such as 4.35.");
  const today = dayIn(s.zone, time);
  const day = s.weighedOn ?? today;
  if (!isDay(day)) throw new Error("Choose a day, with the whole year.");
  if (day > today) throw new Error("This day is still to come.");
  // Weighing again on the same day corrects the sender's own weight.
  const own = s.weights.find((w) => w.by === issuer && w.day === day);
  if (own === undefined) s.weights.push({ by: issuer, day, grams });
  else own.grams = grams;
});

/**
 * Empties the form after `weigh`, or keeps it if `weigh` refuses it. It changes
 * only fields of the tab, so the browser runs it at once, and it cannot meet the
 * next text that somebody types. The page sends its `today`.
 */
export const clearWeight = handler<{ today: string }, State>(
  ({ today }, s) => {
    if (gramsIn(s.typedKg) === undefined) return;
    const day = s.weighedOn ?? today;
    if (!isDay(day) || day > today) return;
    s.typedKg = "";
    s.weighedOn = undefined;
  },
);

export const removeWeight = handler<{ weight: Weight }, State>(
  ({ weight }, s, { issuer }) => {
    if (weight.by !== issuer) throw new Error("Somebody else entered this.");
    s.weights.remove(weight);
  },
);

export const removeAnyWeight = handler<
  RequiresOwner<{ weight: Weight }>,
  State
>(({ weight }, s) => {
  s.weights.remove(weight);
});

export const typeReason = handler<{ value: string }, State>((e, s) => {
  s.reason = e.value;
});

export const chooseVisited = handler<{ value: string }, State>((e, s) => {
  if (e.value !== "") s.visitedOn = e.value;
});

export const typeVaccine = handler<{ value: string }, State>((e, s) => {
  s.vaccine = e.value;
});

export const chooseNext = handler<{ value: string }, State>((e, s) => {
  if (e.value !== "") s.next = e.value;
});

/**
 * Unlike the other dates, this one can be taken away again. That needs a button:
 * an empty field sends the same "" as a field in which somebody types.
 */
export const clearNext = handler<void, State>((_, s) => {
  s.next = "";
});

/** What is wrong with the form for a visit, or "". */
function visitProblem(
  reason: string,
  vaccine: string,
  next: string,
  day: string,
  today: string,
): "" | "empty" | "long" | "day" | "vaccine" | "next" {
  if (reason.trim() === "" && vaccine.trim() === "") return "empty";
  if (reason.length > 200 || vaccine.length > 60) return "long";
  if (!isDay(day) || day > today) return "day";
  if (next !== "" && vaccine.trim() === "") return "vaccine";
  return next !== "" && (!isDay(next) || next <= day) ? "next" : "";
}

export const addVisit = handler<void, State>((_, s, { issuer, time }) => {
  if (!isIn(s.people, issuer)) throw new Error("Join the page first.");
  const { reason, vaccine, next } = s;
  const today = dayIn(s.zone, time);
  const day = s.visitedOn ?? today;
  const problem = visitProblem(reason, vaccine, next, day, today);
  if (problem === "empty") {
    // The second of two quick presses finds the form empty.
    if (next === "") return;
    throw new Error("Name the vaccination.");
  }
  if (problem === "long") throw new Error("Write it in fewer words.");
  if (problem === "day") throw new Error("Choose a day up to today.");
  if (problem === "vaccine") throw new Error("Name the vaccination.");
  if (problem === "next") throw new Error("The next date is after the visit.");
  s.visits.push({
    by: issuer,
    day,
    reason: reason.trim(),
    vaccine: vaccine.trim(),
    next: next === "" ? undefined : next,
  });
});

export const clearVisit = handler<{ today: string }, State>(
  ({ today }, s) => {
    const day = s.visitedOn ?? today;
    if (visitProblem(s.reason, s.vaccine, s.next, day, today) !== "") return;
    s.reason = "";
    s.vaccine = "";
    s.next = "";
    s.visitedOn = undefined;
  },
);

export const removeVisit = handler<{ visit: Visit }, State>(
  ({ visit }, s, { issuer }) => {
    if (visit.by !== issuer) throw new Error("Somebody else entered this.");
    s.visits.remove(visit);
  },
);

export const removeAnyVisit = handler<RequiresOwner<{ visit: Visit }>, State>(
  ({ visit }, s) => {
    s.visits.remove(visit);
  },
);

export const addLine = handler<{ part: Part; text: string }, State>(
  ({ part, text }, s, { issuer }) => {
    if (!isIn(s.people, issuer)) throw new Error("Join the page first.");
    const line = text.trim();
    if (line === "") throw new Error("Write something first.");
    if (line.length > 300) throw new Error("Write it in fewer words.");
    if (s.lines.length >= 60) throw new Error("The sheet is full.");
    s.lines.push({ by: issuer, part, text: line });
  },
);

export const removeLine = handler<{ line: Line }, State>(
  ({ line }, s, { issuer }) => {
    if (line.by !== issuer) throw new Error("Somebody else wrote this.");
    s.lines.remove(line);
  },
);

export const removeAnyLine = handler<RequiresOwner<{ line: Line }>, State>(
  ({ line }, s) => {
    s.lines.remove(line);
  },
);

/** What somebody entered stays. Whoever comes back finds their name on it. */
export const leave = handler<void, State>((_, s, { issuer }) => {
  for (const person of s.people.filter((p) => p.principal === issuer)) {
    s.people.remove(person);
  }
});

export const removePerson = handler<RequiresOwner<{ person: Person }>, State>(
  ({ person }, s) => {
    s.people.remove(person);
  },
);

export const setCat = handler<
  { name?: string; fur?: string; meals?: string },
  State
>(({ name, fur, meals }, s, { issuer }) => {
  if (!isIn(s.people, issuer)) throw new Error("Join the page first.");
  if (name !== undefined) {
    const trimmed = name.trim();
    if (trimmed === "") throw new Error("What is the name of the cat?");
    if (trimmed.length > 40) throw new Error("Use a shorter name.");
    s.cat = trimmed;
  }
  if (fur !== undefined) s.fur = asFur(fur);
  if (meals !== undefined) {
    const count = Number(meals);
    if (!Number.isInteger(count) || count < 1 || count > 3) {
      throw new Error("Choose 1 to 3 meals.");
    }
    s.meals = count;
  }
});

export const setZone = handler<{ zone: string }, State>(
  ({ zone }, s, { issuer, time }) => {
    if (!isIn(s.people, issuer)) throw new Error("Join the page first.");
    // This refuses a zone that does not exist. With one, no page would open.
    if (clockIn(zone, time).hour >= 0) s.zone = zone;
  },
);
