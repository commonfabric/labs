/** What the page stores, and the handlers that change it. */

import {
  decode,
  type Default,
  handler,
  type PerSession,
} from "@commonfabric/pattern-language";
import {
  type Action,
  type Application,
  canDo,
  dateOf,
  dayIn,
  type Days,
  type Field,
  hostOf,
  NEW,
  stageOf,
  type Starters,
  todayOf,
} from "./hunt.ts";

/** What `undo` needs: the application, and how it was before the last press. */
type Last = {
  application: Application;
  action: Action;
  applied?: number;
  talked?: number;
  offer?: number;
  closed?: number;
  yes?: boolean;
  asked?: number;
  due?: number;
  time?: string;
};

/**
 * The place and the days of a row at the moment when somebody opens it. The row
 * and its date fields show these until it is closed. If a new day came back into
 * its field while somebody types, or moved the row, the field would take the next
 * digits for another part of the date.
 */
type Before = Days & { place: number };

export interface State {
  applications: Default<Application[], Starters>;
  last?: Last;

  /**
   * Where the person lives. The page cannot find this out, so it starts with a
   * guess, and shows the day there beside the choice.
   */
  zone: Default<string, "America/New_York">;

  // What this tab shows.
  selected: PerSession<Application | undefined>;

  /** The open row as it was when it was opened. */
  before: PerSession<Before | undefined>;
  closed: PerSession<Default<boolean, false>>;
  most: PerSession<Default<number, 20>>;
}

/**
 * The examples go away with the first real entry. The fields for the rest open
 * at once.
 */
export const add = handler<{ company: string }, State>((e, s, ctx) => {
  const company = e.company.trim();
  if (company === "") throw new Error("Write the name of the company.");
  if (company.length > 80) {
    throw new Error("Use a name of up to 80 characters.");
  }
  if (s.last !== undefined && s.last.application.example === true) {
    s.last = undefined;
  }
  for (const one of s.applications.filter((one) => one.example === true)) {
    s.applications.remove(one);
  }
  const found = dayIn(s.zone, ctx.time);
  s.applications.push({
    company,
    position: "",
    link: "",
    notes: "",
    found,
  });
  s.selected = s.applications.at(-1);
  s.before = { place: NEW, found };
  s.closed = false;
});

/**
 * Every button of an application sends this. The buttons go away after one
 * press, because the row closes. So the second press of a double click never
 * meets the button for the step after this one.
 *
 * "closed" is for a no from the company and for a change of mind. The page does
 * not ask who said no, and does not count it.
 */
export const act = handler<
  { application: Application; action: Action },
  State
>(({ application, action }, s, ctx) => {
  // Another tab can show an older step.
  if (!canDo(application, action)) {
    throw new Error("This application has moved on. Look at it again.");
  }
  const { applied, talked, offer, closed, yes, asked, due, time } = application;
  s.last = {
    application,
    action,
    applied,
    talked,
    offer,
    closed,
    yes,
    asked,
    due,
    time,
  };
  s.selected = undefined;
  const today = todayOf(application, dayIn(s.zone, ctx.time));
  switch (action) {
    case "applied":
      application.applied = today;
      break;
    case "talked":
      application.talked = today;
      break;
    case "asked":
      application.asked = today;
      break;
    case "offer":
      application.offer = today;
      break;
    case "undated":
      break;
    case "yes":
    case "closed":
      application.closed = today;
      application.yes = action === "yes";
      break;
    case "open":
      application.closed = undefined;
      application.yes = undefined;
      break;
    case "back":
      // For a day in the wrong field. A date field cannot be emptied, because
      // it sends "" also while somebody types.
      if (offer !== undefined) application.offer = undefined;
      else if (talked !== undefined) application.talked = undefined;
      else application.applied = undefined;
      break;
  }
  // The next day belonged to the step before. "undated" needs only this.
  application.due = undefined;
  application.time = undefined;
});

export const undo = handler<void, State>((_, s) => {
  const last = s.last;
  if (last === undefined) return;
  const one = last.application;
  one.applied = last.applied;
  one.talked = last.talked;
  one.offer = last.offer;
  one.closed = last.closed;
  one.yes = last.yes;
  one.asked = last.asked;
  one.due = last.due;
  one.time = last.time;
  s.last = undefined;
});

/** Takes the line with "Undo" away, so that a no does not stay in sight. */
export const hide = handler<void, State>((_, s) => {
  s.last = undefined;
});

/** Each field sends only its own text, when the person leaves it. */
export const change = handler<
  {
    application: Application;
    company?: string;
    position?: string;
    notes?: string;
    time?: string;
  },
  State
>((e) => {
  const one = e.application;
  if (e.company !== undefined) {
    const company = e.company.trim();
    if (company === "" || company.length > 80) {
      throw new Error("Use a name of 1 to 80 characters.");
    }
    one.company = company;
  }
  if (e.position !== undefined) {
    if (e.position.length > 120) {
      throw new Error("Use up to 120 characters for the position.");
    }
    one.position = e.position.trim();
  }
  if (e.notes !== undefined) {
    if (e.notes.length > 5000) {
      throw new Error("There is room for 5,000 characters of notes.");
    }
    one.notes = e.notes;
  }
  if (e.time !== undefined) {
    // The field sends "" when somebody empties it.
    if (e.time !== "" && !/^\d\d:\d\d$/.test(e.time)) {
      throw new Error("Enter a time, such as 10:30.");
    }
    one.time = e.time === "" ? undefined : e.time;
  }
});

/**
 * A link opens only if the text field itself sends the address. One that waits
 * in a form for a button stays a plain text, so this field is not in a form.
 */
export const setLink = handler<
  { application: Application; link: string },
  State
>(({ application, link }) => {
  const typed = link.trim();
  if (typed !== "" && hostOf(typed) === "") {
    throw new Error("Copy the whole address, such as https://example.org/job.");
  }
  application.link = typed;
});

/** Corrects the day of a step, or sets the next day that matters. */
export const setDay = handler<
  { application: Application; field: Field; value: string },
  State
>(({ application, field, value }, s, ctx) => {
  // While a person types, a date field sends "" and the years 2, 20 and 202.
  if (value === "") return;
  const date = decode<Temporal.PlainDate>(value);
  if (date.status !== "fulfilled") throw new Error("Enter a date.");
  if (date.value.year < 1000) return;
  const today = dayIn(s.zone, ctx.time);
  const days = dateOf(today).until(date.value).days;
  if (field !== "due" && days > 0) {
    throw new Error("This day is still to come.");
  }
  const day = todayOf(application, today) + days;
  const stage = stageOf(application);
  switch (field) {
    case "found":
      application.found = day;
      break;
    case "applied":
      application.applied = day;
      break;
    case "talked":
      application.talked = day;
      break;
    case "offer":
      application.offer = day;
      break;
    case "due":
      application.due = day;
      break;
  }
  // The last day to apply must not become the day of an interview.
  if (stageOf(application) !== stage) {
    application.due = undefined;
    application.time = undefined;
    if (s.before !== undefined) s.before = { ...s.before, due: undefined };
  }
  // "Undo" would bring back the day from before this correction.
  s.last = undefined;
});

export const select = handler<
  { application: Application | undefined; place: number },
  State
>(({ application, place }, s) => {
  s.selected = application;
  if (application === undefined) return;
  const { found, applied, talked, offer, due } = application;
  s.before = { place, found, applied, talked, offer, due };
});

export const show = handler<{ closed: boolean }, State>(({ closed }, s) => {
  s.closed = closed;
  s.most = 20;
  s.selected = undefined;
});

export const showMore = handler<void, State>((_, s) => {
  s.most += 20;
});

export const remove = handler<{ application: Application }, State>(
  ({ application }, s) => {
    if (s.last !== undefined && s.last.application === application) {
      s.last = undefined;
    }
    s.selected = undefined;
    s.applications.remove(application);
  },
);

/**
 * Asks for the day there first. For a zone that does not exist this fails, and
 * nothing is stored. A stored one would close the page for good.
 */
export const move = handler<{ zone: string }, State>(({ zone }, s, ctx) => {
  dayIn(zone, ctx.time);
  s.zone = zone;
});
