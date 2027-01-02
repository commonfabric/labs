/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Keeps a diary of sleep and draws the last thirty nights as one picture.
 * A new diary shows an example month, until somebody saves the first night.
 *
 * New here: functions with a loop that make something from all rows, such as an
 * average or the lines of a chart, and `find`, which gives the first row that
 * passes a test. `chart.ts` has the loops, and `times.ts` reads and writes times
 * of day.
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
  average,
  down,
  exampleMonth,
  hourName,
  lastMonth,
  lines,
  type Night,
  shortDate,
} from "./chart.ts";
import { clock, dateOf, duration, minutesOf, timeOf } from "./times.ts";

interface State {
  nights: Default<Night[], []>;

  // What this tab has changed in the form. Without a change, it is absent.
  morning: PerSession<string | undefined>;
  asleep: PerSession<string | undefined>;
  awake: PerSession<string | undefined>;
}

const chooseMorning = handler<{ value: string }, State>((e, s) => {
  // While somebody types, a date field sends "" whenever the day does not exist
  // yet. Storing that would empty the field under their hands.
  if (e.value === "") return;
  s.morning = e.value;
  s.asleep = undefined;
  s.awake = undefined;
});

const chooseAsleep = handler<{ value: string }, State>((e, s) => {
  s.asleep = e.value;
});

const chooseAwake = handler<{ value: string }, State>((e, s) => {
  s.awake = e.value;
});

interface Entry {
  morning: string;
  asleep: string;
  awake: string;
}

/**
 * The event has what the page showed. That can lack the last key if somebody
 * presses right after typing it, so what the fields hold comes first.
 */
const save = handler<Entry, State>((e, s, { utcDay }) => {
  const day = s.morning ?? e.morning;
  const from = s.asleep ?? e.asleep;
  const to = s.awake ?? e.awake;
  if (day === "" || from === "" || to === "") {
    throw new Error("Enter the day and both times.");
  }
  const date = Temporal.PlainDate.from(day);
  // `utcDay` is the day in UTC. When somebody in Sydney gets up, the day there
  // is often one day ahead of it, so the handler takes that day as well.
  if (Temporal.PlainDate.compare(date, dateOf(utcDay + 1)) > 0) {
    throw new Error("This morning is still to come.");
  }
  // A date field takes "27" as the year 27.
  if (date.year < 1900) {
    throw new Error("Write all four digits of the year.");
  }
  const awake = minutesOf(to);
  const time = minutesOf(from);
  // Somebody who woke up at 6:45 and fell asleep at 22:45 did so the day before.
  const asleep = time > awake ? time - 1440 : time;
  const hours = (awake - asleep) / 60;
  // `minutesOf` can give `NaN`, and every comparison with it is false.
  if (!(hours > 0 && hours <= 18)) {
    throw new Error("Check the times. A night has up to 18 hours here.");
  }
  // `from` also reads "20270123". Every row has the form "2027-01-23", which the
  // date field and the comparisons below need.
  const morning = date.toString();
  // Saving the same morning again corrects it.
  const night = s.nights.find((row) => row.morning === morning);
  if (night === undefined) {
    s.nights.push({ morning, asleep, awake });
  } else {
    night.asleep = asleep;
    night.awake = awake;
  }
});

const remove = handler<{ morning: string }, State>((e, s) => {
  const night = s.nights.find((row) => row.morning === e.morning);
  if (night === undefined) return;
  // The form keeps the times, so "Save this night" brings the night back.
  s.asleep = timeOf(night.asleep);
  s.awake = timeOf(night.awake);
  s.nights.remove(night);
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const today = dateOf(utcDay);
  const isExample = s.nights.length === 0;
  // The chart ends today, or tomorrow if that night is already saved.
  const tomorrow = today.add({ days: 1 });
  const hasTomorrow = s.nights.some((night) =>
    night.morning === tomorrow.toString()
  );
  const end = hasTomorrow ? tomorrow : today;
  // Days that are written like "2027-01-23" sort correctly as texts, so this needs
  // no dates. Making a date of every night would be so much work after three
  // years that the page could not be opened any more.
  const firstDay = end.subtract({ days: 29 }).toString();
  const lastDay = end.toString();
  const month = s.nights.filter((night) =>
    night.morning >= firstDay && night.morning <= lastDay
  );
  const bars = isExample ? exampleMonth(end) : lastMonth(month, end);
  const asleep = average(bars.map((bar) => bar.asleep));
  const awake = average(bars.map((bar) => bar.awake));

  // The form starts with the day in UTC. Before about 11 in the morning in
  // Sydney, that is still yesterday, and a person there has to choose the day.
  const morning = s.morning ?? today.toString();
  const saved = s.nights.find((night) => night.morning === morning);
  // The times start with those of the saved night, or with usual ones.
  const from = s.asleep ?? (saved ? timeOf(saved.asleep) : "22:45");
  const to = s.awake ?? (saved ? timeOf(saved.awake) : "06:45");
  // A `cf-button` does not tell a screen reader when its text changes. So the
  // button below has this text as its `aria-label` too.
  const saveLabel = saved ? "Correct this night" : "Save this night";
  return {
    isExample,
    count: bars.length,
    average: duration(awake - asleep),
    asleep: clock(asleep),
    awake: clock(awake),
    save: save(s),
    [TITLE]: "Sleep diary",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#4a4db0", dark: "#b7b9f7" } }}>
        <div style="max-width:40rem;margin:0 auto;padding:1.5rem 1rem 3rem;display:grid;gap:1.5rem">
          <header style="display:grid;gap:0.25rem">
            <h1 style="margin:0;font-size:1.25rem">Sleep diary</h1>
            <p style="margin:0;font-size:2.5rem;line-height:1.1;font-weight:700">
              {bars.length > 0 ? duration(awake - asleep) : "No nights"}
            </p>
            <p style="margin:0;color:var(--cf-theme-color-text-muted)">
              {bars.length > 0
                ? `a night on average, from ${clock(asleep)} to ${clock(awake)}`
                : "in the last thirty days"}
            </p>
          </header>

          <section
            aria-label="The last thirty nights"
            style="margin:0;display:grid;gap:0.75rem"
          >
            <div style="display:grid;grid-template-columns:3rem 1fr;row-gap:0.5rem;padding:1rem;border-radius:1rem;background-color:#1b2047;color:#c9cbea;font-size:0.75rem">
              <div style="position:relative">
                {[0, 180, 360, 540].map((minutes) => (
                  <span
                    style={`position:absolute;top:${
                      down(minutes) / 2.1
                    }%;transform:translateY(-50%)`}
                  >
                    {hourName(minutes)}
                  </span>
                ))}
              </div>
              <svg
                viewBox="0 0 300 210"
                role="img"
                aria-label={`A line for each of ${bars.length} nights`}
              >
                <rect y="135" width="300" height="75" rx="4" fill="#282d5e" />
                {[0, 180, 360, 540].map((minutes) => (
                  <line
                    x1="0"
                    x2="300"
                    y1={down(minutes)}
                    y2={down(minutes)}
                    stroke="#5a5f96"
                    stroke-width="0.5"
                  />
                ))}
                <path
                  d={lines(bars, false)}
                  stroke="#b7b9f7"
                  stroke-width="6"
                  stroke-linecap="round"
                />
                <path
                  d={lines(bars, true)}
                  stroke="#f4c56a"
                  stroke-width="6"
                  stroke-linecap="round"
                />
              </svg>
              <span />
              <div style="position:relative;height:1rem">
                {[28, 21, 14, 7, 0].map((ago) => (
                  <span
                    style={`position:absolute;left:${
                      (295 - ago * 10) / 3
                    }%;transform:translateX(-50%);white-space:nowrap`}
                  >
                    {shortDate(end.subtract({ days: ago }))}
                  </span>
                ))}
              </div>
            </div>
            <p style="margin:0;font-size:0.875rem;color:var(--cf-theme-color-text-muted)">
              {isExample
                ? "This is an example month. Your first night replaces it."
                : "The last thirty nights."} Weekends are yellow.
            </p>
          </section>

          <section
            aria-label="Write down a night"
            style="display:flex;flex-wrap:wrap;align-items:end;gap:1rem"
          >
            <label style="display:grid;gap:0.25rem">
              Morning of
              <input
                type="date"
                aria-label="Morning"
                value={morning}
                onInput={chooseMorning(s)}
              />
            </label>
            <label style="display:grid;gap:0.25rem">
              Asleep at
              <input
                type="time"
                aria-label="Asleep at"
                value={from}
                onInput={chooseAsleep(s)}
              />
            </label>
            <label style="display:grid;gap:0.25rem">
              Awake at
              <input
                type="time"
                aria-label="Awake at"
                value={to}
                onInput={chooseAwake(s)}
              />
            </label>
            <div style="display:flex;gap:0.5rem">
              <cf-button
                color="accent"
                variant="solid"
                size="lg"
                aria-label={saveLabel}
                onClick={() =>
                  save(s)({ morning, asleep: from, awake: to })}
              >
                {saveLabel}
              </cf-button>
              {saved && (
                <cf-button
                  color="neutral"
                  variant="ghost"
                  size="lg"
                  onClick={() => remove(s)({ morning })}
                >
                  Remove it
                </cf-button>
              )}
            </div>
          </section>
        </div>
      </cf-theme>
    ),
  };
});
