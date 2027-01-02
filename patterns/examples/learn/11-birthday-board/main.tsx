/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows whose birthday is next, and everybody else in the order of the days.
 *
 * New here: a list that is sorted by a value the page computes, a form with
 * several fields, and a button that brings back the last row that was removed.
 * `dates.ts` finds the next birthday, also for somebody born on February 29, and
 * writes dates in words.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  dateOf,
  inWords,
  monthName,
  nextBirthday,
  weekdayName,
} from "./dates.ts";

/** A birthday returns every year, so the year of birth is a separate field. */
interface Person {
  name: string;

  /** From 1 for January to 12 for December. */
  month: number;
  day: number;

  /** The year of birth. Without it, the page does not show an age. */
  year?: number;
}

interface State {
  people: Default<Person[], [
    { name: "Noor"; month: 1; day: 23; year: 1994 },
    { name: "Jonas"; month: 2; day: 29; year: 2016 },
    { name: "Grandpa Emil"; month: 4; day: 8; year: 1941 },
    { name: "Tomás"; month: 5; day: 17 },
    { name: "Ines"; month: 7; day: 30; year: 1988 },
    { name: "Aiko"; month: 10; day: 4; year: 1990 },
    { name: "Priya"; month: 12; day: 12 },
  ]>;

  /** The person who was removed last, so that they can come back. */
  removed?: { name: string; month: number; day: number; year?: number };

  // What this tab has typed into the form.
  name: PerSession<Default<string, "">>;
  born: PerSession<Default<string, "">>;
  showAge: PerSession<Default<boolean, true>>;
}

function countdown(days: number): string {
  if (days === 0) return "today";
  if (days === 1) return "tomorrow";
  return `in ${days} days`;
}

/** Such as "turns 33", or an empty text without a year of birth. */
function turns(person: Person, date: Temporal.PlainDate): string {
  return person.year === undefined ? "" : `turns ${date.year - person.year}`;
}

/** The line below the name in the list, such as "turns 33 · Saturday". */
function detail(person: Person, date: Temporal.PlainDate): string {
  return [
    turns(person, date),
    weekdayName(date),
    person.month === 2 && person.day === 29 ? "born February 29" : "",
  ].filter((part) => part !== "").join(" · ");
}

const typeName = handler<{ value: string }, State>((e, s) => {
  s.name = e.value;
});

const chooseDate = handler<{ value: string }, State>((e, s) => {
  // While somebody types, a date field sends "" whenever the day does not exist
  // yet. Storing that would empty the field under their hands.
  if (e.value !== "") s.born = e.value;
});

const chooseAge = handler<{ checked: boolean }, State>((e, s) => {
  s.showAge = e.checked;
});

/** The day in the date field, or `undefined` if nobody can be born on it. */
function birthDate(text: string, utcDay: number) {
  if (text === "") return undefined;
  // A date field sends a text such as "1994-01-23", which `from` reads.
  const born = Temporal.PlainDate.from(text);
  // `utcDay` is the day in UTC. In Sydney, the next day has already begun for
  // half of that day, so a baby born today may seem to be born tomorrow.
  const tomorrow = dateOf(utcDay + 1);
  if (Temporal.PlainDate.compare(born, tomorrow) > 0) return undefined;
  // A date field takes "94" as the year 94.
  return born.year < 1900 ? undefined : born;
}

/**
 * The button sends no values. What the page shows can lack the last key if
 * somebody presses right after typing it, and the fields in `s` have it.
 */
const add = handler<void, State>((_, s, { utcDay }) => {
  // The second of two quick presses finds the form empty.
  if (s.name === "" && s.born === "") return;
  const name = s.name.trim();
  if (name === "") throw new Error("Whose birthday is it?");
  const born = birthDate(s.born, utcDay);
  if (born === undefined) {
    throw new Error("Choose a day up to today, and write the whole year.");
  }
  s.people.push({
    name,
    month: born.month,
    day: born.day,
    year: s.showAge ? born.year : undefined,
  });
});

/**
 * Empties the form. `add` changes what everybody shares, so the server runs it,
 * and its answer comes late. It would meet the next name that somebody types.
 * This handler changes only fields of the tab, so the browser runs it at once.
 * The page sends `utcDay`, because only the server has the one of a handler.
 */
const clearForm = handler<{ utcDay: number }, State>(({ utcDay }, s) => {
  // `add` refuses such an entry, and then the form stays.
  if (s.name.trim() === "") return;
  if (birthDate(s.born, utcDay) === undefined) return;
  s.name = "";
  s.born = "";
  s.showAge = true;
});

/**
 * The next person moves up under the pointer, so the second press of a double
 * click can remove that one too. `putBack` is for that one.
 */
const forget = handler<{ person: Person }, State>(({ person }, s) => {
  const { name, month, day, year } = person;
  s.removed = { name, month, day, year };
  s.people.remove(person);
});

/** A removed row is gone, so this adds a new one with the same content. */
const putBack = handler<void, State>((_, s) => {
  if (s.removed === undefined) return;
  const { name, month, day, year } = s.removed;
  s.people.push({ name, month, day, year });
  s.removed = undefined;
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  // The day changes at midnight in UTC. The page shows which day it takes for
  // today, because that can differ from the day where you are.
  const today = dateOf(utcDay);
  // Compute the days for each person first, and then sort by them. This list holds
  // only what the sort and the filters below need. The texts are made where the
  // page shows them, because a sorted list with many texts is much more work.
  const board = s.people
    .map((person) => {
      const date = nextBirthday(person, today);
      return { person, date, days: today.until(date).days };
    })
    .toSorted((a, b) => a.days - b.days);
  // Two people can share a day, so the first place is a list too.
  const wait = board[0]?.days ?? 0;
  const next = board.filter((row) => row.days === wait);
  const later = board.filter((row) => row.days > wait);
  const remove = forget(s);
  return {
    board: board.map((row) => ({
      name: row.person.name,
      countdown: countdown(row.days),
      date: inWords(row.date),
      event: turns(row.person, row.date) || "has a birthday",
    })),
    add: add(s),
    [TITLE]: "Birthdays",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b0305c", dark: "#f59dbb" } }}>
        <div style="overflow-wrap:anywhere;grid-template-columns:minmax(0, 1fr);max-width:34rem;margin:0 auto;padding:1.5rem 1rem 3rem;display:grid;gap:2rem">
          <header style="display:flex;justify-content:space-between;align-items:baseline;gap:1rem">
            <h1 style="margin:0;font-size:1.25rem">Birthdays</h1>
            <span style="color:var(--cf-theme-color-text-muted)">
              {inWords(today)}
            </span>
          </header>

          {next.length > 0 && (
            <section
              aria-label="Next birthday"
              style="display:grid;justify-items:center;gap:1rem;text-align:center"
            >
              <svg
                viewBox="0 0 200 130"
                width="200"
                height="130"
                aria-hidden="true"
              >
                <ellipse cx="100" cy="118" rx="92" ry="9" fill="#d9b8a0" />
                <rect
                  x="28"
                  y="58"
                  width="144"
                  height="58"
                  rx="10"
                  fill="#f6d5b8"
                />
                <rect x="28" y="84" width="144" height="8" fill="#b0305c" />
                <path
                  d="M28 68 a10 10 0 0 1 10 -10 h124 a10 10 0 0 1 10 10 v6 a9 9 0 0 1 -18 0 a9 9 0 0 1 -18 0 a9 9 0 0 1 -18 0 a9 9 0 0 1 -18 0 a9 9 0 0 1 -18 0 a9 9 0 0 1 -18 0 a9 9 0 0 1 -18 0 a9 9 0 0 1 -18 0 z"
                  fill="#e0668f"
                />
                {[64, 88, 112, 136].map((x) => (
                  <g transform={`translate(${x} 0)`}>
                    <rect x="-3" y="28" width="6" height="30" fill="#6fa8c9" />
                    {wait === 0 && (
                      <path
                        d="M0 6 C7 15 6 24 0 25 C-6 24 -7 15 0 6 Z"
                        fill="#f5a623"
                      />
                    )}
                  </g>
                ))}
              </svg>
              {next.map((row) => (
                <div style="display:grid;gap:0.25rem">
                  <strong style="font-size:2.25rem;line-height:1.15">
                    {row.person.name}
                  </strong>
                  <span style="font-size:1.25rem">
                    {turns(row.person, row.date) || "has a birthday"}{" "}
                    {countdown(row.days)}
                  </span>
                  <span style="color:var(--cf-theme-color-text-muted)">
                    {inWords(row.date)}
                  </span>
                  <span>
                    <cf-button
                      color="neutral"
                      variant="ghost"
                      size="sm"
                      aria-label={`Remove ${row.person.name}`}
                      onClick={() => remove({ person: row.person })}
                    >
                      Remove
                    </cf-button>
                  </span>
                </div>
              ))}
            </section>
          )}

          <ol
            aria-label="Later birthdays"
            style="margin:0;padding:0;display:grid"
          >
            {later.map((row) => (
              <li style="display:flex;align-items:center;gap:0.75rem;padding:0.75rem 0;border-top:1px solid var(--cf-theme-color-border)">
                <span
                  aria-hidden="true"
                  style="display:grid;justify-items:center;width:3rem;border-radius:0.5rem;overflow:hidden;border:1px solid var(--cf-theme-color-border)"
                >
                  <span style="justify-self:stretch;text-align:center;font-size:0.6875rem;font-weight:600;padding:0.125rem 0;background-color:var(--cf-theme-color-accent);color:var(--cf-theme-color-accent-foreground)">
                    {monthName(row.date.month).slice(0, 3)}
                  </span>
                  <span style="font-size:1.25rem;font-weight:700;padding:0.125rem 0">
                    {row.date.day}
                  </span>
                </span>
                <span style="flex:1;min-width:0;display:grid">
                  <strong>{row.person.name}</strong>
                  <span style="font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
                    {detail(row.person, row.date)}
                  </span>
                </span>
                <span style="font-size:0.875rem">{countdown(row.days)}</span>
                <cf-button
                  color="neutral"
                  variant="ghost"
                  size="icon"
                  aria-label={`Remove ${row.person.name}`}
                  onClick={() =>
                    remove({ person: row.person })}
                >
                  ×
                </cf-button>
              </li>
            ))}
          </ol>

          {s.removed !== undefined && (
            <div
              role="status"
              style="position:sticky;bottom:1rem;display:flex;align-items:center;gap:1rem;padding:0.5rem 1rem;border:1px solid var(--cf-theme-color-border);border-radius:var(--cf-theme-border-radius);background-color:var(--cf-theme-color-surface)"
            >
              <span style="flex:1;min-width:0">
                {s.removed.name} is removed.
              </span>
              <cf-button variant="outline" onClick={putBack(s)}>Undo</cf-button>
            </div>
          )}

          <form
            role="form"
            aria-label="Add a birthday"
            onSubmit={() => clearForm(s)({ utcDay })}
            style="display:grid;gap:0.75rem"
          >
            <h2 style="margin:0;font-size:1rem">Add somebody</h2>
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
              <input
                aria-label="Name"
                placeholder="Name"
                value={s.name}
                onInput={typeName(s)}
                style="flex:1 1 10rem;min-width:0"
              />
              <input
                type="date"
                aria-label="Day of birth"
                value={s.born}
                onInput={chooseDate(s)}
              />
            </div>
            <label style="display:flex;align-items:center;gap:0.5rem">
              <cf-checkbox
                aria-label="Show how old they turn"
                checked={s.showAge}
                oncf-change={chooseAge(s)}
              />
              Show how old they turn
            </label>
            {/* A press, or Enter in a field, also submits the form. */}
            <button
              type="submit"
              onClick={add(s)}
              style="justify-self:start;padding:0.5rem 1rem;border:none;border-radius:var(--cf-theme-border-radius);font-weight:600;background-color:var(--cf-theme-color-accent);color:var(--cf-theme-color-accent-foreground)"
            >
              Add birthday
            </button>
          </form>
        </div>
      </cf-theme>
    ),
  };
});
