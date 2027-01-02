/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Shows the plants on a windowsill. The leaves of a plant hang when it needs
 * water, and rise when somebody presses "Water".
 *
 * New here: dates with `Temporal.PlainDate`, a stored date that can be absent,
 * the present day in a view and in a handler, `decode`, which reads a date from
 * a text, and values that are computed for each row.
 */

import {
  decode,
  type Default,
  handler,
  pattern,
  type PatternState,
  type PerSession,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  leafPath,
  leafTurn,
  type Plant,
  type StartingPlants,
} from "./plant.ts";

interface State {
  plants: Default<Plant[], StartingPlants>;
  selected: PerSession<Plant | undefined>;

  /**
   * What the date field shows: the day from when the plant was selected. It does
   * not follow the changes that somebody types. A day that comes back into the
   * field at that moment would make it begin the year again.
   */
  shownDay: PerSession<Default<string, "">>;
}

/** The date of a day that is counted from January 1, 1970. */
function dateOf(day: number): Temporal.PlainDate {
  return new Temporal.PlainDate(1970, 1, 1).add({ days: day });
}

/** The form in which a date field takes its value, such as "2027-01-02". */
function dateText(date: Temporal.PlainDate | undefined): string {
  return date === undefined ? "" : date.toString();
}

/** Days until the plant needs water. Zero is today, and below zero is late. */
function daysLeft(plant: Plant, today: Temporal.PlainDate): number {
  if (plant.watered === undefined) return 0;
  const next = plant.watered.add({ days: plant.everyDays });
  return today.until(next).days;
}

function whenText(days: number): string {
  if (days < -1) return `${-days} days late`;
  if (days === -1) return "1 day late";
  if (days === 0) return "Water today";
  if (days === 1) return "Water tomorrow";
  return `Water in ${days} days`;
}

/** `ctx.utcDay` is the number of the present day, as the page gets it below. */
const water = handler<{ plant: Plant }, State>(({ plant }, s, ctx) => {
  plant.watered = dateOf(ctx.utcDay);
  // The date field would still show the day before.
  if (s.selected === plant) s.selected = undefined;
});

const select = handler<{ plant: Plant }, State>(({ plant }, s) => {
  s.selected = plant;
  s.shownDay = dateText(plant.watered);
});

const close = handler<void, State>((_, s) => {
  s.selected = undefined;
});

/**
 * A date field sends a text such as "2027-01-02". While a person types the year
 * 2027, it sends the years 2, 20 and 202 first. The handler ignores them.
 */
const setWatered = handler<{ plant: Plant; date: string }, State>(
  ({ plant, date }, _, ctx) => {
    // It sends "" while the day does not exist yet.
    if (date === "") return;
    // The result of `decode` says in `status` whether the text was a date.
    const day = decode<Temporal.PlainDate>(date);
    if (day.status !== "fulfilled") throw new Error("Enter a date.");
    if (day.value.year < 1000) return;
    // The server knows the day in UTC. In Sydney, the next day has already
    // begun for half of that day, so a date may be one day ahead.
    const latest = dateOf(ctx.utcDay + 1);
    if (Temporal.PlainDate.compare(day.value, latest) > 0) {
      throw new Error("Enter a day that is not in the future.");
    }
    plant.watered = day.value;
  },
);

const setEvery = handler<{ plant: Plant; days: string }, State>((e) => {
  const days = Number(e.days);
  // Without an upper limit, the next date could be too far away to exist.
  if (!Number.isInteger(days) || days < 1 || days > 365) {
    throw new Error("Enter a number of days from 1 to 365.");
  }
  e.plant.everyDays = days;
});

const add = handler<{ name: string }, State>(({ name }, s) => {
  if (name.trim() === "") throw new Error("Enter the name of the plant.");
  s.plants.push({ name: name.trim(), kind: "peace lily", everyDays: 7 });
  s.selected = s.plants.at(-1);
  s.shownDay = "";
});

const remove = handler<{ plant: Plant }, State>(({ plant }, s) => {
  s.selected = undefined;
  s.plants.remove(plant);
});

const labelStyle =
  "display:grid;gap:0.25rem;font-size:0.875rem;color:var(--cf-theme-color-text-muted)";

export default pattern((s: PatternState<State>, { utcDay }) => {
  // The day changes at midnight in UTC, for the page and for the handlers. That
  // can be a few hours before or after midnight where the plants are.
  const today = dateOf(utcDay);
  const dry = s.plants.filter((plant) => daysLeft(plant, today) <= 0);
  const summary = `Water today: ${dry.length} of ${s.plants.length} plants`;
  const places = [-1, -0.55, -0.2, 0.2, 0.55, 1];
  const plant = s.selected;
  return {
    plants: s.plants.map((plant) => ({
      name: plant.name,
      when: whenText(daysLeft(plant, today)),
    })),
    summary,
    add: add(s),
    [TITLE]: "Plant care",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#3b7a45", dark: "#8fd19a" } }}>
        <div style="display:grid;gap:1.5rem;box-sizing:border-box;width:100%;max-width:58rem;margin:0 auto;padding:1.5rem 1rem">
          <header>
            <h1 style="margin:0;font-size:1.5rem">Plant care</h1>
            <p
              role="status"
              style="margin:0.25rem 0 0;color:var(--cf-theme-color-text-muted)"
            >
              {summary}
            </p>
          </header>
          <section
            aria-label="Windowsill"
            style="display:grid;grid-template-columns:repeat(auto-fill, minmax(8.5rem, 1fr));row-gap:1.5rem"
          >
            {s.plants.map((plant) => {
              const days = daysLeft(plant, today);
              const thirsty = days <= 0;
              return (
                <div style="display:flex;flex-direction:column;align-items:center;gap:0.25rem;text-align:center">
                  <button
                    type="button"
                    aria-label={`Change ${plant.name}`}
                    style="width:100%;padding:1rem 0 0;border:0;border-bottom:10px solid #b9a88c;border-radius:0;line-height:0;cursor:pointer;background-color:var(--cf-theme-color-primary-soft)"
                    onClick={() =>
                      select(s)({ plant })}
                  >
                    <svg viewBox="0 0 120 160" width="120" height="160">
                      <path d="M34 98 L86 98 L80 160 L40 160Z" fill="#b8633f" />
                      <rect
                        x="30"
                        y="94"
                        width="60"
                        height="12"
                        rx="3"
                        fill="#cf7a52"
                      />
                      {places.map((place) => (
                        <path
                          d={leafPath(plant.kind)}
                          transform={leafTurn(plant.kind, place, thirsty)}
                          fill={thirsty ? "#a9a04e" : "#4f9a4a"}
                          stroke={thirsty ? "#7d7536" : "#2f6b33"}
                        />
                      ))}
                    </svg>
                  </button>
                  <strong>{plant.name}</strong>
                  <span style="color:var(--cf-theme-color-text-muted)">
                    {whenText(days)}
                  </span>
                  <cf-button
                    variant={thirsty ? "solid" : "ghost"}
                    aria-label={`Water ${plant.name}`}
                    onClick={() => water(s)({ plant })}
                  >
                    Water
                  </cf-button>
                </div>
              );
            })}
          </section>
          {plant !== undefined && (
            <section
              aria-label="Selected plant"
              style="display:flex;flex-wrap:wrap;align-items:flex-end;gap:1rem;padding:1.25rem;border:1px solid var(--cf-theme-color-border);border-radius:12px;background-color:var(--cf-theme-color-surface)"
            >
              <h2 style="flex:1 0 100%;margin:0;font-size:1.125rem">
                {plant.name}
              </h2>
              <label style={labelStyle}>
                Last watered
                <input
                  aria-label="Last watered"
                  type="date"
                  value={s.shownDay}
                  onChange={(e) => setWatered(s)({ plant, date: e.value })}
                />
              </label>
              <label style={labelStyle}>
                Days between waterings
                <input
                  aria-label="Days between waterings"
                  type="number"
                  value={String(plant.everyDays)}
                  onChange={(e) => setEvery(s)({ plant, days: e.value })}
                />
              </label>
              <cf-button onClick={close(s)}>Done</cf-button>
              <cf-button
                variant="ghost"
                onClick={() => remove(s)({ plant })}
              >
                Remove this plant
              </cf-button>
            </section>
          )}
          <cf-message-input
            aria-label="Name of a new plant"
            placeholder="Add a plant by its name"
            buttonText="Add"
            oncf-send={(e) => add(s)({ name: e.message })}
          />
        </div>
      </cf-theme>
    ),
  };
});
