/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows a trip across time zones as a map and a timeline.
 *
 * New here: `Temporal.ZonedDateTime`, which is a point in time together with
 * the clock of a place, a map that is drawn from coordinates, and a timeline
 * whose entries depend on the entry before them.
 */

import {
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import { LAND } from "./land.ts";
import {
  DATE_LINE,
  dotsOf,
  endStyle,
  frameOf,
  linesOf,
  startStyle,
  waysOf,
  worldAt,
} from "./map.ts";
import type { SpringTrip } from "./sample.ts";
import {
  daysOf,
  inHours,
  type Kind,
  type Leg,
  pointInTime,
  timelineOf,
} from "./trip.ts";

/** What `undo` needs to know about a leg. */
type Removed = {
  kind: Kind;
  from: string;
  leaves: number;
  to: string;
  lands: number;
};

interface State {
  legs: Default<Leg[], SpringTrip>;

  /** The leg that was removed last. */
  last?: Removed;

  /** Whether the timeline also shows the clock at home. */
  showHome: PerUser<Default<boolean, false>>;

  // The form for the next leg.
  kind: PerSession<Default<string, "Flight">>;
  /** Empty means the city where the trip ends so far. */
  from: PerSession<Default<string, "">>;
  departs: PerSession<Default<string, "">>;
  to: PerSession<Default<string, "">>;
  arrives: PerSession<Default<string, "">>;
}

const toggleHome = handler<{ checked: boolean }, State>((e, s) => {
  s.showHome = e.checked;
});
const chooseKind = handler<{ value: string }, State>((e, s) => {
  s.kind = e.value;
});
const chooseFrom = handler<{ value: string }, State>((e, s) => {
  s.from = e.value;
});
const chooseTo = handler<{ value: string }, State>((e, s) => {
  s.to = e.value;
});
const typeDeparts = handler<{ value: string }, State>((e, s) => {
  // While somebody types, a date field sends "" whenever the day does not exist
  // yet. Storing that would empty the field under their hands.
  if (e.value !== "") s.departs = e.value;
});
const typeArrives = handler<{ value: string }, State>((e, s) => {
  if (e.value !== "") s.arrives = e.value;
});

function kindOf(text: string): Kind {
  const kinds: Kind[] = ["Flight", "Train", "Bus", "Ferry", "Drive"];
  const kind = kinds.find((one) => one === text);
  if (kind === undefined) throw new Error("Choose how you travel.");
  return kind;
}

const add = handler<{ from: string }, State>(({ from }, s) => {
  const { to, departs, arrives } = s;
  // The page describes all legs at once, and that has a limit.
  if (s.legs.length >= 12) throw new Error("A trip can have 12 legs.");
  if (to === "") throw new Error("Choose where you go.");
  if (departs === "" || arrives === "") {
    throw new Error("Enter both times, as they are on the ticket.");
  }
  // A date field takes "27" as the year 27. Both texts begin with the year, so
  // they can be compared as texts.
  if (departs < "1900" || arrives < "1900") {
    throw new Error("Write all four digits of the year.");
  }
  // Each time is on the clock of its own city. Only as points in time can the
  // two be compared.
  const leaves = pointInTime(departs, from);
  const lands = pointInTime(arrives, to);
  if (lands <= leaves) {
    throw new Error("This arrives before it leaves. Check the days.");
  }
  if (lands - leaves > 30 * 24 * 3_600_000) {
    throw new Error("This takes more than 30 days. Check the dates.");
  }
  s.legs.push({ kind: kindOf(s.kind), from, leaves, to, lands });
  s.from = "";
  s.to = "";
  s.departs = "";
  s.arrives = "";
  // An older leg that came back now could be one more than 12.
  s.last = undefined;
});

/**
 * The next leg moves up when one goes, so the second of two quick presses can
 * remove that one too. `undo` brings it back.
 */
const remove = handler<{ leg: Leg }, State>(({ leg }, s) => {
  const { kind, from, leaves, to, lands } = leg;
  s.last = { kind, from, leaves, to, lands };
  s.legs.remove(leg);
});

const undo = handler<void, State>((_, s) => {
  if (s.last === undefined) return;
  const { kind, from, leaves, to, lands } = s.last;
  s.legs.push({ kind, from, leaves, to, lands });
  s.last = undefined;
});

const STOP =
  "display:grid;grid-template-columns:4.25rem 1fr;gap:0.75rem;align-items:baseline";

const TIME = "font-size:1.25rem;text-align:right";

const FIELD =
  "box-sizing:border-box;width:100%;height:2.75rem;padding:0.5rem;border:1px solid var(--cf-theme-color-border);border-radius:0.5rem;background-color:var(--cf-theme-color-background);color:var(--cf-theme-color-text);font-size:1rem;font-family:var(--cf-theme-font-family)";

const SUBMIT =
  "padding:0.5rem 1rem;border:none;border-radius:var(--cf-theme-border-radius);font-weight:600;background-color:var(--cf-theme-color-accent);color:var(--cf-theme-color-accent-foreground)";

export default pattern((s: PatternState<State>) => {
  const cities = [
    "Apia",
    "Auckland",
    "Bangkok",
    "Buenos Aires",
    "Cairo",
    "Cape Town",
    "Delhi",
    "Honolulu",
    "Kathmandu",
    "Lisbon",
    "London",
    "Mexico City",
    "Nairobi",
    "New York",
    "Paris",
    "Portland",
    "Reykjavik",
    "San Francisco",
    "Singapore",
    "Sydney",
    "Tokyo",
    "Zurich",
  ];

  const legs = s.legs.toSorted((a, b) => a.leaves - b.leaves);
  const home = legs.at(0)?.from ?? "Tokyo";
  const end = legs.at(-1)?.to ?? home;

  // An entry says what happened since the leg before. So one function goes
  // through all legs, and each row below takes its entry from the result.
  const timeline = timelineOf(legs);
  const travel = timeline.reduce((sum, { minutes }) => sum + minutes, 0);
  const ways = waysOf(legs);
  const frame = frameOf(ways);
  const route = [home, ...legs.map((leg) => leg.to)].join(", ");

  return {
    timeline,
    lines: linesOf(ways),
    [TITLE]: "Itinerary",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#3550a8", dark: "#a5b8f8" } }}>
        <div style="display:grid;gap:1.5rem;box-sizing:border-box;width:100%;max-width:44rem;margin:0 auto;padding:1.5rem 1rem 3rem">
          <header>
            <h1 style="margin:0;font-size:1.5rem">
              {legs.length === 0 ? "Plan a trip" : daysOf(timeline)}
            </h1>
            <p style="margin:0.25rem 0 0;color:var(--cf-theme-color-text-muted)">
              {legs.length === 0
                ? "Add the first leg below."
                : `${inHours(travel)} on the way`}
            </p>
          </header>
          {legs.length > 0 && (
            <div style="position:relative;aspect-ratio:2/1;overflow:hidden;border-radius:0.75rem;background-color:var(--cf-theme-color-background)">
              <div style="color:var(--cf-theme-color-primary)">
                <svg
                  role="img"
                  aria-label={`Map of the trip: ${route}`}
                  viewBox={`${frame.x} ${frame.y} ${frame.width} ${frame.height}`}
                  width="100%"
                >
                  <g transform={`translate(${worldAt(frame)} 0)`}>
                    {/* Enough for a trip that goes around the world twice. */}
                    {[-720, -360, 0, 360, 720].map((x) => (
                      <g transform={`translate(${x} 0)`}>
                        <path d={LAND} fill="currentColor" fill-opacity="0.2" />
                        <path
                          d={DATE_LINE}
                          stroke="currentColor"
                          stroke-opacity="0.5"
                          stroke-width={frame.width / 500}
                        />
                      </g>
                    ))}
                  </g>
                  <path
                    d={linesOf(ways)}
                    fill="none"
                    stroke="currentColor"
                    stroke-width={frame.width / 200}
                  />
                  <path
                    d={dotsOf(ways)}
                    stroke="currentColor"
                    stroke-width={frame.width / 50}
                    stroke-linecap="round"
                  />
                </svg>
              </div>
              {legs.map((leg) => (
                <span
                  aria-hidden="true"
                  style={startStyle(legs, ways, legs.indexOf(leg), frame)}
                >
                  {leg.from}
                </span>
              ))}
              {legs.map((leg) => (
                <span
                  aria-hidden="true"
                  style={endStyle(legs, ways, legs.indexOf(leg), frame)}
                >
                  {leg.to}
                </span>
              ))}
            </div>
          )}
          {legs.length > 0 && (
            <div>
              <cf-checkbox checked={s.showHome} oncf-change={toggleHome(s)}>
                Also show the time in {home}
              </cf-checkbox>
            </div>
          )}
          <section aria-label="Timeline">
            {legs.map((leg) => {
              const entry = timeline[legs.indexOf(leg)];
              return entry && (
                <article>
                  {entry.before !== "" && (
                    <p style="margin:0;padding:1rem 0 1rem 5rem;color:var(--cf-theme-color-text-muted)">
                      {entry.before}
                    </p>
                  )}
                  <div style={STOP}>
                    <strong style={TIME}>{entry.departs}</strong>
                    <span>
                      <strong>{leg.from}</strong> {entry.departsOn}
                      {s.showHome && entry.departsAtHome !== "" && (
                        <span style="display:block;color:var(--cf-theme-color-text-muted)">
                          {entry.departsAtHome} in {home}
                        </span>
                      )}
                    </span>
                  </div>
                  <div style="display:grid;gap:0.25rem;margin:0.25rem 0 0.25rem 4.25rem;padding:0.5rem 0 0.5rem 0.75rem;border-left:3px solid var(--cf-theme-color-primary)">
                    <div style="display:flex;align-items:center;justify-content:space-between;gap:0.5rem">
                      <span>{leg.kind}, {inHours(entry.minutes)}</span>
                      <cf-button
                        variant="ghost"
                        size="sm"
                        aria-label={`Remove ${leg.from} to ${leg.to}`}
                        onClick={() => remove(s)({ leg })}
                      >
                        Remove
                      </cf-button>
                    </div>
                    {entry.notes !== "" && (
                      <span style="color:var(--cf-theme-color-text-muted)">
                        {entry.notes}
                      </span>
                    )}
                  </div>
                  <div style={STOP}>
                    <strong style={TIME}>{entry.arrives}</strong>
                    <span>
                      <strong>{leg.to}</strong> {entry.arrivesOn}
                      {s.showHome && entry.arrivesAtHome !== "" && (
                        <span style="display:block;color:var(--cf-theme-color-text-muted)">
                          {entry.arrivesAtHome} in {home}
                        </span>
                      )}
                    </span>
                  </div>
                </article>
              );
            })}
          </section>
          {s.last !== undefined && (
            <div
              role="status"
              style="display:flex;flex-wrap:wrap;align-items:center;gap:0.5rem"
            >
              <cf-button variant="outline" onClick={undo(s)}>Undo</cf-button>
              <span>{s.last.from} to {s.last.to} is removed.</span>
            </div>
          )}
          <form
            role="form"
            aria-label="Next leg"
            onSubmit={() =>
              add(s)({ from: s.from || end })}
            style="display:grid;gap:1rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:0.75rem"
          >
            <h2 style="margin:0;font-size:1.0625rem">Where to next?</h2>
            <div style="display:grid;grid-template-columns:repeat(auto-fit, minmax(13rem, 1fr));gap:0.75rem">
              <label>
                From
                <select
                  aria-label="From"
                  value={s.from}
                  onChange={chooseFrom(s)}
                  style={FIELD}
                >
                  <option value="">{end}</option>
                  {cities.map((city) => <option value={city}>{city}</option>)}
                </select>
              </label>
              {/* This field sends a day and a time as "2027-03-11T21:00". */}
              <label>
                Departs, by the clock there
                <input
                  type="datetime-local"
                  aria-label="Departs"
                  value={s.departs}
                  onChange={typeDeparts(s)}
                  style={FIELD}
                />
              </label>
              <label>
                To
                <select
                  aria-label="To"
                  value={s.to}
                  onChange={chooseTo(s)}
                  style={FIELD}
                >
                  <option value="">Choose a city</option>
                  {cities.map((city) => <option value={city}>{city}</option>)}
                </select>
              </label>
              <label>
                Arrives, by the clock there
                <input
                  type="datetime-local"
                  aria-label="Arrives"
                  value={s.arrives}
                  onChange={typeArrives(s)}
                  style={FIELD}
                />
              </label>
              <label>
                By
                <select
                  aria-label="By"
                  value={s.kind}
                  onChange={chooseKind(s)}
                  style={FIELD}
                >
                  <option value="Flight">Flight</option>
                  <option value="Train">Train</option>
                  <option value="Bus">Bus</option>
                  <option value="Ferry">Ferry</option>
                  <option value="Drive">Drive</option>
                </select>
              </label>
            </div>
            <div>
              <button type="submit" style={SUBMIT}>Add to the trip</button>
            </div>
          </form>
        </div>
      </cf-theme>
    ),
  };
});
