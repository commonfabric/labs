/** What is stored about an application, and what it asks for next. */

/** One application. Its stage follows from the days and is not stored. */
export interface Application {
  company: string;
  position: string;

  /** The address of the advertisement, or an empty text. */
  link: string;
  notes: string;

  // The day of each step, counted from January 1, 1970. Whole numbers are less
  // work than dates, and the page looks at all applications at once.
  found: number;
  applied?: number;

  /** The latest talk. */
  talked?: number;
  offer?: number;
  closed?: number;

  /** Whether it was closed with a yes. */
  yes?: boolean;

  /** The day on which the person asked again after a long silence. */
  asked?: number;

  /**
   * The next day that matters. The stage gives it its meaning: the last day to
   * apply, an interview, or the last day to answer an offer.
   */
  due?: number;

  /** The time of an interview, such as "10:30". */
  time?: string;

  /** For an example, today is always day 100. So it never gets old. */
  example?: boolean;
}

export type Starters = [
  {
    company: "Harbor Maps";
    position: "Map designer";
    link: "";
    notes: "Talk with Dana, who leads the team. Ask who draws the sea charts.";
    found: 78;
    applied: 84;
    due: 101;
    time: "10:30";
    example: true;
  },
  {
    company: "Lumen Library";
    position: "Exhibition assistant";
    link: "";
    notes: "Needs two letters. Aunt Ruth knows somebody there.";
    found: 96;
    due: 104;
    example: true;
  },
  {
    company: "Fern & Field";
    position: "Illustrator";
    link: "";
    notes: "";
    found: 80;
    applied: 84;
    example: true;
  },
  {
    company: "Oak Street Press";
    position: "Layout designer";
    link: "";
    notes: "Good talk with Milan about children's books.";
    found: 70;
    applied: 72;
    talked: 95;
    example: true;
  },
  {
    company: "City Transit";
    position: "Information designer";
    link: "";
    notes: "";
    found: 90;
    applied: 93;
    example: true;
  },
  {
    company: "Blue Kettle";
    position: "Packaging designer";
    link: "";
    notes: "They liked the tea labels.";
    found: 60;
    applied: 61;
    talked: 75;
    offer: 98;
    due: 106;
    example: true;
  },
  {
    company: "North Museum";
    position: "Graphic designer";
    link: "";
    notes: "Jo said to write again in the fall.";
    found: 55;
    applied: 58;
    talked: 69;
    closed: 82;
    example: true;
  },
  {
    company: "Paperworks";
    position: "Production assistant";
    link: "";
    notes: "";
    found: 62;
    applied: 64;
    closed: 79;
    example: true;
  },
  {
    company: "Quick Signs";
    position: "Sign maker";
    link: "";
    notes: "Too far away.";
    found: 66;
    closed: 67;
    example: true;
  },
];

export type Stage = "Found" | "Applied" | "Talked" | "Offer" | "Closed";

export function stageOf(one: Application): Stage {
  if (one.closed !== undefined) return "Closed";
  if (one.offer !== undefined) return "Offer";
  if (one.talked !== undefined) return "Talked";
  return one.applied === undefined ? "Found" : "Applied";
}

/** How many steps it has made, from 1 for "Found" to 4 for "Offer". */
export function stepsOf(one: Application): number {
  if (one.offer !== undefined) return 4;
  if (one.talked !== undefined) return 3;
  return one.applied === undefined ? 1 : 2;
}

/** Today, as the days of this application count it. */
export function todayOf(one: Application, today: number): number {
  return one.example === true ? 100 : today;
}

/** After this many days without an answer it is fair to ask. */
const PATIENCE = 14;

/** After this many days an answer is unlikely, and asking is no task any more. */
const GIVEN_UP = 60;

/** What is further away than this waits under "Later". */
const SOON = 7;

/** One that was found today is near the top: its fields are still to fill in. */
export const NEW = 1.5;

/** How many days nothing has happened, neither from them nor from here. */
function silence(one: Application, today: number): number {
  const last = Math.max(one.applied ?? 0, one.talked ?? 0, one.asked ?? 0);
  return todayOf(one, today) - last;
}

/**
 * For sorting. The smallest number comes first. A day counts as the days until
 * then, so a day that is over comes before all others.
 */
export function orderOf(one: Application, today: number): number {
  const stage = stageOf(one);
  if (one.due !== undefined && stage !== "Closed") {
    const days = one.due - todayOf(one, today);
    // An offer needs more thought than the other days.
    return stage === "Offer" ? Math.min(days, 2) : days;
  }
  switch (stage) {
    case "Offer":
      return 2;
    case "Found": {
      // Older ones are between 6 and 7, with the newest one first.
      const age = todayOf(one, today) - one.found;
      return age === 0 ? NEW : 6 + Math.min(1, age / 1000);
    }
    case "Applied":
    case "Talked": {
      const days = silence(one, today);
      if (days >= GIVEN_UP) return 200;
      // Of those who can still answer, the one that is next to ask comes first.
      return days >= PATIENCE ? 5 : 100 + PATIENCE - days;
    }
    case "Closed":
      // The one that was closed last comes first.
      return 1000 + todayOf(one, today) - (one.closed ?? 0);
  }
}

export function isSoon(order: number): boolean {
  return order <= SOON;
}

/** The day where the person lives, for a time in seconds since 1970. */
export function dayIn(zone: string, seconds: number): number {
  const date = Temporal.Instant.fromEpochMilliseconds(seconds * 1000)
    .toZonedDateTimeISO(zone).toPlainDate();
  return new Temporal.PlainDate(1970, 1, 1).until(date).days;
}

export function dateOf(day: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day });
}

/** The date of a stored day, which an example counts in its own way. */
function storedDate(one: Application, day: number, today: number) {
  return dateOf(day - todayOf(one, today) + today);
}

function weekday(date: Temporal.PlainDate): string {
  const names = "Monday Tuesday Wednesday Thursday Friday Saturday Sunday";
  return names.split(" ")[date.dayOfWeek - 1] ?? "";
}

function monthAndDay(date: Temporal.PlainDate): string {
  const names =
    "January February March April May June July August September October November December";
  return `${names.split(" ")[date.month - 1] ?? ""} ${date.day}`;
}

/** Such as "Saturday, January 2". */
export function inWords(day: number): string {
  const date = dateOf(day);
  return `${weekday(date)}, ${monthAndDay(date)}`;
}

/** Such as "tomorrow", "on Friday" or "on January 21". */
function when(one: Application, day: number, today: number): string {
  const days = day - todayOf(one, today);
  if (days === -1) return "yesterday";
  if (days < 0) return `${-days} days ago`;
  if (days === 0) return "today";
  if (days === 1) return "tomorrow";
  const date = storedDate(one, day, today);
  if (days < 7) return `on ${weekday(date)}`;
  // Another year can be a slip in the date field, so the page shows it.
  const year = date.year === dateOf(today).year ? "" : `, ${date.year}`;
  return `on ${monthAndDay(date)}${year}`;
}

/** What to do next, or what the page waits for. */
export function advice(one: Application, today: number): string {
  const due = one.due;
  const over = due !== undefined && due < todayOf(one, today);
  const day = due === undefined ? "" : when(one, due, today);
  switch (stageOf(one)) {
    case "Found":
      if (due === undefined) return "Ready to apply";
      return over ? `The advertisement closed ${day}` : `Apply. Closes ${day}`;
    case "Applied":
    case "Talked": {
      if (over) return "How was the interview?";
      if (due !== undefined) {
        return `Interview ${day}${
          one.time === undefined ? "" : ` at ${one.time}`
        }`;
      }
      const days = silence(one, today);
      if (days >= GIVEN_UP) return `No answer for ${days} days. Close it?`;
      if (days >= PATIENCE) return `No answer for ${days} days. Ask again?`;
      return one.talked === undefined
        ? "Waiting for an answer"
        : "Waiting for news after the talk";
    }
    case "Offer":
      if (due === undefined) return "You have an offer";
      return `You have an offer. Answer ${over ? "was due" : "by"} ${
        day.replace("on ", "")
      }`;
    case "Closed":
      return one.yes === true
        ? "You said yes"
        : `Closed ${when(one, one.closed ?? 0, today)}`;
  }
}

/** What other programs and the tests get to know about an application. */
export function summary(one: Application, today: number) {
  return {
    company: one.company,
    advice: advice(one, today),
    soon: isSoon(orderOf(one, today)),
  };
}

/** The calendar leaf beside a row: a date, or the days of a silence. */
export function leaf(one: Application, today: number) {
  const day = one.closed ?? one.due;
  if (day !== undefined) {
    const date = storedDate(one, day, today);
    return { top: monthAndDay(date).slice(0, 3), big: `${date.day}` };
  }
  const since = stageOf(one) === "Found"
    ? todayOf(one, today) - one.found
    : stageOf(one) === "Offer"
    ? todayOf(one, today) - (one.offer ?? 0)
    : silence(one, today);
  return { top: since === 1 ? "day" : "days", big: `${Math.max(0, since)}` };
}

/** What the field for the next day asks for. */
export function dueLabel(one: Application): string {
  switch (stageOf(one)) {
    case "Found":
      return "Closes on";
    case "Applied":
    case "Talked":
      return "Next interview on";
    case "Offer":
    case "Closed":
      return "Answer by";
  }
}

/** The part of an address between "https://" and the first slash. */
export function hostOf(address: string): string {
  const parts = address.match(
    /^https?:\/\/([a-z0-9.-]+(?::\d+)?)(?:[\/?#]\S*)?$/i,
  );
  return parts === null ? "" : parts[1].toLowerCase();
}

/** A new search can begin some day, so the good news stays for a month. */
export function isNews(one: Application, today: number): boolean {
  const closed = one.closed ?? 0;
  return one.yes === true && todayOf(one, today) - closed <= 30;
}

/** The line at the top of the page. */
export function headline(
  tasks: number,
  open: number,
  accepted: string | undefined,
): string {
  if (accepted !== undefined) return `You said yes to ${accepted}`;
  if (tasks > 0) {
    return tasks === 1 ? "One thing to do" : `${tasks} things to do`;
  }
  return open === 0 ? "What would you like to do?" : "Nothing to do right now";
}

/** What a button does with an application. */
export type Action =
  | "applied"
  | "talked"
  | "asked"
  | "offer"
  | "yes"
  | "undated"
  | "closed"
  | "open"
  | "back";

/** Whether this is a step that the application can take now. */
export function canDo(one: Application, action: Action): boolean {
  const stage = stageOf(one);
  switch (action) {
    case "applied":
      return stage === "Found";
    case "talked":
      return stage === "Applied" || stage === "Talked";
    case "asked":
      return (stage === "Applied" || stage === "Talked") &&
        one.due === undefined;
    case "offer":
      return stage === "Talked";
    case "yes":
      return stage === "Offer";
    case "undated":
      return stage !== "Closed" && one.due !== undefined;
    case "closed":
      return stage !== "Closed";
    case "open":
      return stage === "Closed";
    case "back":
      return stage !== "Closed" && stage !== "Found";
  }
}

export function actionText(action: Action): string {
  switch (action) {
    case "applied":
      return "I applied";
    case "talked":
      return "We talked";
    case "asked":
      return "I asked again";
    case "offer":
      return "They made an offer";
    case "yes":
      return "I said yes";
    case "undated":
      return "The date is off";
    case "closed":
      return "Mark as closed";
    case "open":
      return "Open it again";
    case "back":
      return "Take back the last step";
  }
}

/** What the page says after the press. The name of the company comes before. */
export function doneText(action: Action): string {
  switch (action) {
    case "applied":
      return "you applied";
    case "talked":
      return "you talked";
    case "asked":
      return "you asked again";
    case "offer":
      return "you have an offer";
    case "yes":
      return "you said yes";
    case "undated":
      return "without a date";
    case "closed":
      return "closed";
    case "open":
      return "open again";
    case "back":
      return "one step back";
  }
}

/** A day that a person can correct. */
export type Field = "found" | "applied" | "talked" | "offer" | "due";

/** The days of an application that a person can correct. */
export type Days = {
  found: number;
  applied?: number;
  talked?: number;
  offer?: number;
  due?: number;
};

function dayOf(days: Days, field: Field): number | undefined {
  switch (field) {
    case "found":
      return days.found;
    case "applied":
      return days.applied;
    case "talked":
      return days.talked;
    case "offer":
      return days.offer;
    case "due":
      return days.due;
  }
}

/** What the date field shows for it, such as "2027-01-02". */
export function dayText(
  one: Application,
  days: Days | undefined,
  field: Field,
  today: number,
): string {
  const day = days === undefined ? undefined : dayOf(days, field);
  return day === undefined ? "" : storedDate(one, day, today).toString();
}
