/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * The moon tonight, the next full moon, and all moons of a year on one poster.
 * Below them are nights to remember or to look forward to, each with its moon.
 *
 * Practice for level 3. Uses what 11, 12 and 13 show. `moon.ts` computes and
 * draws the moon and says how exact that is, and `nights.ts` has the starting
 * nights and writes dates in words.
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
  bigMoon,
  dayOf,
  disks,
  fullMoons,
  litParts,
  nextDay,
  noonOf,
  percentLit,
  phaseAt,
  phaseName,
  SEAS,
} from "./moon.ts";
import {
  countdown,
  dateOf,
  dayNumber,
  inWords,
  monthName,
  type Night,
  type StartingNights,
} from "./nights.ts";

interface State {
  nights: Default<Night[], StartingNights>;

  /** The night that was removed last, for `undo`. */
  last?: Removed;

  /** Whether the page shows the moon as people south of the equator see it. */
  south: Default<boolean, false>;

  /** The year on the poster. Absent means the present year. */
  year: PerSession<number | undefined>;

  // What this tab has typed into the form.
  name: PerSession<Default<string, "">>;
  date: PerSession<Default<string, "">>;
}

type Removed = { name: string; date: string };

/** Two quick presses send the same `shown`, so the stored year counts first. */
const turn = handler<{ shown: number; by: number }, State>((e, s) => {
  s.year = Math.min(2200, Math.max(1800, (s.year ?? e.shown) + e.by));
});

const chooseSide = handler<{ checked: boolean }, State>((e, s) => {
  s.south = e.checked;
});

const typeName = handler<{ value: string }, State>((e, s) => {
  s.name = e.value;
});

/**
 * While somebody corrects the day to 05, the field is empty after the 0. Storing
 * that would empty the month and the year on the page too.
 */
const chooseDate = handler<{ value: string }, State>((e, s) => {
  if (e.value !== "") s.date = e.value;
});

/** Refuses a night without a name or a day. */
function check(name: string, date: string): void {
  if (name.trim() === "") throw new Error("What happens in this night?");
  if (date === "") throw new Error("Choose the day of this night.");
  const { year } = Temporal.PlainDate.from(date);
  // A date field takes "27" as the year 27.
  if (year < 1800 || year > 2200) {
    throw new Error("Choose a year from 1800 to 2200, with all four digits.");
  }
}

/**
 * The button sends no values. What the page shows can lack the last letter if
 * somebody presses right after typing it, and the fields in `s` have it.
 */
const keep = handler<void, State>((_, s) => {
  check(s.name, s.date);
  // With about 95 nights the page would be more work than a page may do.
  if (s.nights.length >= 80) {
    throw new Error("There is room for 80 nights. Remove one first.");
  }
  s.nights.push({ name: s.name.trim(), date: s.date });
});

/**
 * Empties the form after a press on its button. `keep` runs on the server, so
 * its answer would come so late that it meets what the person types next. This
 * handler only changes what belongs to the tab, and runs in the browser at once.
 */
const clearForm = handler<void, State>((_, s) => {
  // What `keep` refuses stays in the form.
  check(s.name, s.date);
  s.name = "";
  s.date = "";
});

const remove = handler<{ night: Night }, State>(({ night }, s) => {
  // Somebody else may have removed it a moment ago.
  if (!s.nights.includes(night)) return;
  s.last = { name: night.name, date: night.date };
  s.nights.remove(night);
});

const undo = handler<void, State>((_, s) => {
  const last = s.last;
  if (last === undefined) return;
  s.nights.push({ name: last.name, date: last.date });
  s.last = undefined;
});

/** What the page says about the moon of one night. */
function describe(night: Night, today: number) {
  const date = Temporal.PlainDate.from(night.date);
  const day = dayNumber(date);
  const phase = phaseAt(noonOf(day));
  return {
    name: night.name,
    phase,
    moon: `${phaseName(phase)}, ${percentLit(phase)}% lit`,
    when: `${inWords(date)}, ${date.year}${
      day < today ? "" : ` · ${countdown(day - today)}`
    }`,
  };
}

const MUTED = "color:var(--cf-theme-color-text-muted);font-size:0.875rem";
const ON_SKY =
  "min-width:2.75rem;min-height:2.75rem;border:1px solid #58648f;border-radius:50%;background-color:transparent;color:#eef0fa;font-size:1.25rem;cursor:pointer";

export default pattern((s: PatternState<State>, { time }) => {
  // The moon is the same for everybody at this hour. The days are days in UTC,
  // so an evening in America already shows the date of the next day.
  const now = time({ hours: 1 });
  const today = dayOf(now);
  const phase = phaseAt(now);
  // From the start of today on, so that a full moon stays here until midnight.
  const full = nextDay(0.5, today);
  const dark = nextDay(0, today);
  const date = dateOf(today);
  const year = s.year ?? date.year;
  const months = [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
  // Dates written like "2027-07-17" are in order when their texts are.
  const nights = s.nights.toSorted((a, b) =>
    a.date < b.date ? -1 : a.date > b.date ? 1 : 0
  );
  const turnBy = turn(s);
  const removeNight = remove(s);
  return {
    moon: `${phaseName(phase)}, ${percentLit(phase)}% lit`,
    nextFull: `${inWords(dateOf(full))}, ${countdown(full - today)}`,
    nextNew: `${inWords(dateOf(dark))}, ${countdown(dark - today)}`,
    year,
    fullMoons: months.map((month) => {
      const first = new Temporal.PlainDate(year, month, 1);
      return fullMoons(dayNumber(first), first.daysInMonth).days;
    }),
    nights: nights.map((night) => {
      const { name, moon, when } = describe(night, today);
      return { name, moon, when };
    }),
    turn: turnBy,
    [TITLE]: "Moon calendar",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#44548a", dark: "#b9c4f0" } }}>
        <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:2rem;box-sizing:border-box;width:100%;max-width:46rem;margin:0 auto;padding:1rem 0 3rem;overflow-wrap:anywhere">
          <section
            aria-label="The moon tonight"
            style="display:grid;grid-template-columns:minmax(0, 1fr);gap:2rem;padding:2rem 0.75rem;border-radius:1.25rem;background-color:#0f1430;color:#eef0fa"
          >
            <div style="display:flex;flex-wrap:wrap;align-items:center;justify-content:center;gap:1.5rem 3rem">
              <svg
                viewBox="0.5 0.5 9 9"
                width="220"
                height="220"
                aria-hidden="true"
              >
                <circle cx="5" cy="5" r="4" fill="#232a50" />
                <path d={bigMoon(phase, s.south)} fill="#f6f0da" />
                <path
                  d={SEAS}
                  transform={s.south ? "rotate(180 5 5)" : "rotate(0)"}
                  fill="#000000"
                  fill-opacity="0.16"
                />
              </svg>
              <div style="display:grid;gap:1.25rem">
                <div>
                  <h1 style="margin:0;font-size:2rem;line-height:1.15">
                    {phaseName(phase)}
                  </h1>
                  <p style="margin:0.25rem 0 0;color:#b9c1e0">
                    {percentLit(phase)}% of it is lit tonight
                  </p>
                </div>
                <div>
                  <strong style="color:#ffd873">
                    Full moon {countdown(full - today)}
                  </strong>
                  <div>{inWords(dateOf(full))}</div>
                </div>
                <div>
                  <strong>New moon {countdown(dark - today)}</strong>
                  <div>{inWords(dateOf(dark))}</div>
                </div>
              </div>
            </div>

            <div style="display:grid;grid-template-columns:minmax(0, 1fr);gap:0.25rem">
              <div style="display:flex;align-items:center;justify-content:center;gap:1rem;margin-bottom:0.5rem">
                <button
                  type="button"
                  aria-label="Year before"
                  style={ON_SKY}
                  onClick={() =>
                    turnBy({ shown: year, by: -1 })}
                >
                  ‹
                </button>
                <h2
                  role="status"
                  style="margin:0;font-size:1.5rem;letter-spacing:0.2em"
                >
                  {year}
                </h2>
                <button
                  type="button"
                  aria-label="Year after"
                  style={ON_SKY}
                  onClick={() => turnBy({ shown: year, by: 1 })}
                >
                  ›
                </button>
              </div>
              {months.map((month) => {
                const first = new Temporal.PlainDate(year, month, 1);
                const days = first.daysInMonth;
                const start = dayNumber(first);
                const full = fullMoons(start, days);
                const isNow = year === date.year && month === date.month;
                const name = monthName(month);
                return (
                  <div style="display:grid;grid-template-columns:1.75rem minmax(0, 1fr) 2.25rem;align-items:center;gap:0.5rem;font-size:0.8125rem">
                    <span>{name.slice(0, 3)}</span>
                    <svg
                      viewBox="0 0 310 10"
                      role="img"
                      aria-label={full.days === ""
                        ? `No full moon in ${name}`
                        : `Full moon on ${name} ${full.days}`}
                    >
                      <path d={disks(days)} fill="#232a50" />
                      <path d={litParts(start, days, s.south)} fill="#cfd5ec" />
                      <path d={full.path} fill="#ffc93c" />
                      {isNow && (
                        <circle
                          cx={date.day * 10 - 5}
                          cy="5"
                          r="4.6"
                          fill="none"
                          stroke="#ff8a5c"
                          stroke-width="0.8"
                        />
                      )}
                    </svg>
                    <span
                      aria-hidden="true"
                      style="color:#ffd873;font-variant-numeric:tabular-nums"
                    >
                      {full.days}
                    </span>
                  </div>
                );
              })}
              <p style="margin:0.75rem 0 0;padding:0 0.25rem;font-size:0.8125rem;color:#b9c1e0">
                Full moons are yellow, with their days beside them, and a ring
                marks today. Days are days in UTC, so in New York the next one
                begins at 7 or 8 in the evening. From 1901 to 2100, the times
                behind them are at most 23 minutes off, so a day can be wrong
                only for a moon that is full around midnight in UTC.
              </p>
            </div>
          </section>

          <label style="display:flex;align-items:center;gap:0.5rem">
            <cf-checkbox
              aria-label="Show the moon as seen south of the equator"
              checked={s.south}
              oncf-change={chooseSide(s)}
            />
            Show the moon as seen south of the equator
          </label>

          <section
            aria-label="Nights"
            style="display:grid;grid-template-columns:minmax(0, 1fr);gap:1rem"
          >
            <h2 style="margin:0;font-size:1.25rem">The moon on other nights</h2>
            {nights.map((night) => {
              const row = describe(night, today);
              return (
                <div style="display:flex;align-items:center;gap:1rem">
                  <svg
                    viewBox="0.5 0.5 9 9"
                    width="44"
                    height="44"
                    aria-hidden="true"
                  >
                    <circle cx="5" cy="5" r="4.3" fill="#232a50" />
                    <path d={bigMoon(row.phase, s.south)} fill="#f6f0da" />
                  </svg>
                  <div style="flex:1;min-width:0">
                    <strong>{row.name}</strong>
                    <div>{row.moon}</div>
                    <div style={MUTED}>{row.when}</div>
                  </div>
                  <cf-button
                    color="neutral"
                    variant="ghost"
                    size="lg"
                    aria-label={`Remove ${row.name}`}
                    onClick={() => removeNight({ night })}
                  >
                    ×
                  </cf-button>
                </div>
              );
            })}
            {s.last !== undefined && (
              <div
                role="status"
                style="display:flex;align-items:center;gap:1rem"
              >
                {
                  /* On the left. On the right, a second quick press would hit
                    the "×" of the night that comes back. */
                }
                <cf-button color="accent" variant="outline" onClick={undo(s)}>
                  Undo
                </cf-button>
                <span style="flex:1;min-width:0">
                  {s.last.name} is removed.
                </span>
              </div>
            )}
            <form
              role="form"
              aria-label="Add a night"
              onSubmit={clearForm(s)}
              style="display:flex;flex-wrap:wrap;gap:0.5rem"
            >
              <input
                aria-label="What happens in the night"
                placeholder="A birth, a hike, a wedding"
                value={s.name}
                onInput={typeName(s)}
                style="flex:1 1 14rem;min-width:0;min-height:2.75rem;box-sizing:border-box"
              />
              <input
                type="date"
                aria-label="Day of the night"
                value={s.date}
                onInput={chooseDate(s)}
                style="min-height:2.75rem;box-sizing:border-box"
              />
              {/* A press, or Enter in a field, also submits the form. */}
              <button
                type="submit"
                onClick={keep(s)}
                style="min-height:2.75rem;padding:0 1.25rem;border:none;border-radius:var(--cf-theme-border-radius);font-weight:600;cursor:pointer;background-color:var(--cf-theme-color-accent);color:var(--cf-theme-color-accent-foreground)"
              >
                See its moon
              </button>
            </form>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
