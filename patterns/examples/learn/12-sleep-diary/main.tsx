/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Keeps a diary of sleep and draws the last thirty nights as one picture.
 * A new diary shows an example month, until somebody saves the first night.
 *
 * New here: loops that go through all rows, averages, and a chart that a
 * function builds from the rows.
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

/**
 * One night. Both times are minutes from midnight, and a time before midnight
 * is negative. So 23:15 is -45, and no calculation has to pass midnight.
 */
interface Night {
  /**
   * The day of waking up, as a date field writes it: "2027-01-23". An index
   * can find a row by a text, and not by a `Temporal.PlainDate`.
   */
  morning: string;
  asleep: number;
  awake: number;
}

interface State {
  nights: Default<Night[], []>;

  // What this tab has changed in the form. An empty text means no change.
  morning: PerSession<Default<string, "">>;
  asleep: PerSession<Default<string, "">>;
  awake: PerSession<Default<string, "">>;
}

function dateOf(utcDay: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: utcDay });
}

/** Reads a text such as "22:45". Evening times count as before midnight. */
function minutesOf(time: string, evening: boolean): number {
  const minutes = Number(time.slice(0, 2)) * 60 + Number(time.slice(3, 5));
  return evening && minutes >= 720 ? minutes - 1440 : minutes;
}

/** The opposite of `minutesOf`, such as "22:45" for -75. */
function timeOf(minutes: number): string {
  const rounded = (Math.round(minutes) + 1440) % 1440;
  const hour = `${Math.floor(rounded / 60)}`.padStart(2, "0");
  const minute = `${rounded % 60}`.padStart(2, "0");
  return `${hour}:${minute}`;
}

/** Such as "10:45 PM". */
function clock(minutes: number): string {
  const time = timeOf(minutes);
  const hour = Number(time.slice(0, 2));
  const half = hour < 12 ? "AM" : "PM";
  return `${hour % 12 === 0 ? 12 : hour % 12}${time.slice(2)} ${half}`;
}

/** Such as "1/23". */
function shortDate(date: Temporal.PlainDate): string {
  return `${date.month}/${date.day}`;
}

/** Such as "6 AM", for the edge of the chart. */
function hourName(minutes: number): string {
  return clock(minutes).replace(":00", "");
}

/** Such as "7 h 20 min". */
function duration(minutes: number): string {
  const rounded = Math.round(minutes);
  return `${Math.floor(rounded / 60)} h ${rounded % 60} min`;
}

/** What the chart and the averages need of a night. */
interface Bar {
  /** Days before today, from 0 to 29. */
  ago: number;
  weekend: boolean;
  asleep: number;
  awake: number;
}

/** A month that looks real. It ends today, on whatever day that is. */
function exampleMonth(today: Temporal.PlainDate): Bar[] {
  const bars: Bar[] = [];
  for (let ago = 29; ago >= 0; ago--) {
    const morning = today.subtract({ days: ago });
    // Nobody writes down every night.
    if (morning.day % 12 === 5) continue;
    const weekend = morning.dayOfWeek >= 6;
    const later = weekend ? 75 : 0;
    bars.push({
      ago,
      weekend,
      asleep: -70 + later + (morning.day * 37) % 55,
      awake: 385 + later + (morning.day * 23) % 45,
    });
  }
  return bars;
}

/** The saved nights of the last thirty days. */
function lastMonth(nights: Night[], today: Temporal.PlainDate): Bar[] {
  const bars: Bar[] = [];
  for (const { morning, asleep, awake } of nights) {
    const day = Temporal.PlainDate.from(morning);
    const ago = day.until(today).days;
    if (ago < 0 || ago > 29) continue;
    bars.push({ ago, weekend: day.dayOfWeek >= 6, asleep, awake });
  }
  return bars;
}

function average(numbers: number[]): number {
  let sum = 0;
  for (const number of numbers) sum += number;
  return numbers.length === 0 ? 0 : sum / numbers.length;
}

/** The place of a time in the chart, which goes from 9 PM to 11 AM. */
function down(minutes: number): number {
  return Math.max(0, Math.min(840, minutes + 180)) / 4;
}

/**
 * One line for each night, from falling asleep to waking up. A path can hold
 * any number of lines: M moves to a place, and V draws up or down from there.
 */
function lines(bars: Bar[], weekend: boolean): string {
  let path = "";
  for (const bar of bars) {
    if (bar.weekend !== weekend) continue;
    path += `M${295 - bar.ago * 10} ${down(bar.asleep)}V${down(bar.awake)}`;
  }
  return path;
}

const chooseMorning = handler<{ value: string }, State>((e, s) => {
  s.morning = e.value;
  s.asleep = "";
  s.awake = "";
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

const save = handler<Entry, State>((e, s, { utcDay }) => {
  const morning = Temporal.PlainDate.from(e.morning);
  if (Temporal.PlainDate.compare(morning, dateOf(utcDay)) > 0) {
    throw new Error("This morning is still to come.");
  }
  const asleep = minutesOf(e.asleep, true);
  const awake = minutesOf(e.awake, false);
  // A text that is no time gives `NaN`, which is not greater than anything.
  if (!(awake > asleep)) {
    throw new Error("Waking up comes after falling asleep.");
  }
  // Saving the same morning again corrects it.
  const night = s.nights.find((row) => row.morning === e.morning);
  if (night === undefined) {
    s.nights.push({ morning: e.morning, asleep, awake });
  } else {
    night.asleep = asleep;
    night.awake = awake;
  }
  s.asleep = "";
  s.awake = "";
});

const remove = handler<{ morning: string }, State>((e, s) => {
  const night = s.nights.find((row) => row.morning === e.morning);
  if (night !== undefined) s.nights.remove(night);
});

export default pattern((s: PatternState<State>, { utcDay }) => {
  const today = dateOf(utcDay);
  const isExample = s.nights.length === 0;
  const bars = isExample ? exampleMonth(today) : lastMonth(s.nights, today);
  const asleep = average(bars.map((bar) => bar.asleep));
  const awake = average(bars.map((bar) => bar.awake));

  const morning = s.morning === "" ? today.toString() : s.morning;
  const saved = s.nights.find((night) => night.morning === morning);
  // The form starts with the saved night, or with usual times.
  const from = s.asleep || (saved ? timeOf(saved.asleep) : "22:45");
  const to = s.awake || (saved ? timeOf(saved.awake) : "06:45");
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
        <main style="max-width:40rem;margin:0 auto;padding:1.5rem 1rem 3rem;display:grid;gap:1.5rem">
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
                    {shortDate(today.subtract({ days: ago }))}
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
            {saved
              ? (
                <div style="display:flex;gap:0.5rem">
                  <cf-button
                    color="accent"
                    variant="solid"
                    size="lg"
                    onClick={() =>
                      save(s)({ morning, asleep: from, awake: to })}
                  >
                    Correct this night
                  </cf-button>
                  <cf-button
                    color="neutral"
                    variant="ghost"
                    size="lg"
                    onClick={() => remove(s)({ morning })}
                  >
                    Remove it
                  </cf-button>
                </div>
              )
              : (
                <cf-button
                  color="accent"
                  variant="solid"
                  size="lg"
                  onClick={() => save(s)({ morning, asleep: from, awake: to })}
                >
                  Save this night
                </cf-button>
              )}
          </section>
        </main>
      </cf-theme>
    ),
  };
});
