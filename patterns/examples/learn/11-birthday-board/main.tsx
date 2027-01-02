/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows whose birthday is next, and everybody else in the order of the days.
 *
 * New here: calendar dates with `Temporal.PlainDate`, a list that is sorted by
 * a value the page computes, and a birthday that exists only in leap years.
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

  // What this tab has typed into the form.
  name: PerSession<Default<string, "">>;
  born: PerSession<Default<string, "">>;
  showAge: PerSession<Default<boolean, true>>;
}

/** The runtime counts days from the start of 1970. This makes one a date. */
function dateOf(utcDay: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
}

function monthName(month: number): string {
  const names = [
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
  ];
  return names[month - 1] ?? "";
}

function weekdayName(date: Temporal.PlainDate): string {
  const names = ["Mon", "Tues", "Wednes", "Thurs", "Fri", "Satur", "Sun"];
  // `dayOfWeek` is 1 for Monday and 7 for Sunday.
  return `${names[date.dayOfWeek - 1] ?? ""}day`;
}

/**
 * The day on which a birthday is celebrated in a year. `daysInMonth` knows the
 * leap years, so February 29 becomes February 28 in the other years.
 */
function birthdayIn(year: number, month: number, day: number) {
  const length = new Temporal.PlainDate(year, month, 1).daysInMonth;
  return new Temporal.PlainDate(year, month, Math.min(day, length));
}

/** The birthday of this year, or of next year if this one is over. */
function nextBirthday(month: number, day: number, today: Temporal.PlainDate) {
  const thisYear = birthdayIn(today.year, month, day);
  if (Temporal.PlainDate.compare(thisYear, today) >= 0) return thisYear;
  return birthdayIn(today.year + 1, month, day);
}

/** Such as "Saturday, January 23". A page cannot show a date object itself. */
function inWords(date: Temporal.PlainDate): string {
  return `${weekdayName(date)}, ${monthName(date.month)} ${date.day}`;
}

function countdown(days: number): string {
  if (days === 0) return "today";
  if (days === 1) return "tomorrow";
  return `in ${days} days`;
}

/** What the page says about one person. */
function upcoming(person: Person, today: Temporal.PlainDate) {
  const date = nextBirthday(person.month, person.day, today);
  const days = today.until(date).days;
  return {
    person,
    name: person.name,
    days,
    countdown: countdown(days),
    date: inWords(date),
    month: monthName(date.month).slice(0, 3),
    day: date.day,
    event: person.year === undefined
      ? "has a birthday"
      : `turns ${date.year - person.year}`,
    detail: [
      person.year === undefined ? "" : `turns ${date.year - person.year}`,
      weekdayName(date),
      person.month === 2 && person.day === 29 ? "born February 29" : "",
    ].filter((part) => part !== "").join(" · "),
  };
}

const typeName = handler<{ value: string }, State>((e, s) => {
  s.name = e.value;
});

const chooseDate = handler<{ value: string }, State>((e, s) => {
  s.born = e.value;
});

const chooseAge = handler<{ checked: boolean }, State>((e, s) => {
  s.showAge = e.checked;
});

const add = handler<void, State>((_, s, { utcDay }) => {
  const name = s.name.trim();
  if (name === "") throw new Error("Whose birthday is it?");
  if (s.born === "") throw new Error("Choose the day of birth.");
  // A date field sends a text such as "1994-01-23", which `from` reads.
  const born = Temporal.PlainDate.from(s.born);
  const today = dateOf(utcDay);
  if (Temporal.PlainDate.compare(born, today) > 0) {
    throw new Error("This day is still to come.");
  }
  s.people.push({
    name,
    month: born.month,
    day: born.day,
    year: s.showAge ? born.year : undefined,
  });
  s.name = "";
  s.born = "";
  s.showAge = true;
});

const forget = handler<{ person: Person }, State>(({ person }, s) => {
  s.people.remove(person);
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const today = dateOf(utcDay);
  // Compute the days for each person first, and then sort by them.
  const board = s.people
    .map((person) => upcoming(person, today))
    .toSorted((a, b) => a.days - b.days);
  // Two people can share a day, so the first place is a list too.
  const wait = board[0]?.days ?? 0;
  const next = board.filter((row) => row.days === wait);
  const later = board.filter((row) => row.days > wait);
  const remove = forget(s);
  return {
    board: board.map((row) => ({
      name: row.name,
      countdown: row.countdown,
      date: row.date,
      event: row.event,
    })),
    add: add(s),
    [TITLE]: "Birthdays",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#b0305c", dark: "#f59dbb" } }}>
        <main style="max-width:34rem;margin:0 auto;padding:1.5rem 1rem 3rem;display:grid;gap:2rem">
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
                    {row.name}
                  </strong>
                  <span style="font-size:1.25rem">
                    {row.event} {row.countdown}
                  </span>
                  <span style="color:var(--cf-theme-color-text-muted)">
                    {row.date}
                  </span>
                  <span>
                    <cf-button
                      color="neutral"
                      variant="ghost"
                      size="sm"
                      aria-label={`Remove ${row.name}`}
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
                    {row.month}
                  </span>
                  <span style="font-size:1.25rem;font-weight:700;padding:0.125rem 0">
                    {row.day}
                  </span>
                </span>
                <span style="flex:1;min-width:0;display:grid">
                  <strong>{row.name}</strong>
                  <span style="font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
                    {row.detail}
                  </span>
                </span>
                <span style="font-size:0.875rem">{row.countdown}</span>
                <cf-button
                  color="neutral"
                  variant="ghost"
                  size="icon"
                  aria-label={`Remove ${row.name}`}
                  onClick={() =>
                    remove({ person: row.person })}
                >
                  ×
                </cf-button>
              </li>
            ))}
          </ol>

          <form
            role="form"
            aria-label="Add a birthday"
            onSubmit={add(s)}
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
            <button
              type="submit"
              style="justify-self:start;padding:0.5rem 1rem;border:none;border-radius:var(--cf-theme-border-radius);font-weight:600;background-color:var(--cf-theme-color-accent);color:var(--cf-theme-color-accent-foreground)"
            >
              Add birthday
            </button>
          </form>
        </main>
      </cf-theme>
    ),
  };
});
