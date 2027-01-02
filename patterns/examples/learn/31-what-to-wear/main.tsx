/** @jsxImportSource @commonfabric/pattern-language */
/** @jsxImportSourceTypes @commonfabric/pattern-language */

/**
 * Hangs today's clothes on a line, chosen from the wardrobe for the weather.
 *
 * New here: `fetchText`, which asks a web service. Its value is first waiting
 * and then has a result or an error. The page shows all three, and it is useful
 * without the service too. `fetchJson` is the same with an answer that is
 * already taken apart. It accepts only the fields that its type declares, and a
 * weather service sends many more.
 */

import {
  type Default,
  fetchText,
  handler,
  isUnavailable,
  pattern,
  type PatternState,
  type PerUser,
  TITLE,
  UI,
} from "@commonfabric/pattern-language";
import {
  degreesOf,
  type Feel,
  type Garment,
  outfit,
  outline,
  placeOf,
  type StartingClothes,
} from "./clothes.ts";
import {
  explain,
  forecastPath,
  readForecast,
  type Town,
  type Towns,
} from "./forecast.ts";
import { Wardrobe } from "./wardrobe.tsx";

interface State {
  clothes: StartingClothes;

  towns: Towns;

  /**
   * The town that this person chose. A request cannot read a `PerSession`
   * value, so it is `PerUser`. It is `undefined` again for everybody who chose
   * a town that somebody removes.
   */
  town?: PerUser<Town>;

  /** What the person says about the weather. It counts more than the forecast. */
  feel?: PerUser<Feel>;
  rain: PerUser<Default<boolean, false>>;
}

const chooseTown = handler<{ town: Town }, State>(({ town }, s) => {
  s.town = town;
  s.feel = undefined;
});

const addTown = handler<{ text: string }, State>(({ text }, s) => {
  const parts = text.match(/^(.+?)[ ,]+(-?[\d.]+)[ ,]+(-?[\d.]+)$/);
  if (parts === null) {
    throw new Error(
      "Write the name, latitude and longitude, such as Porto 41.15 -8.61.",
    );
  }
  const [latitude, longitude] = [Number(parts[2]), Number(parts[3])];
  if (!(Math.abs(latitude) <= 90 && Math.abs(longitude) <= 180)) {
    throw new Error(
      "A latitude is from -90 to 90, and a longitude from -180 to 180.",
    );
  }
  s.towns.push({
    name: parts[1],
    latitude: parts[2],
    longitude: parts[3],
  });
});

const removeTown = handler<{ town: Town }, State>(({ town }, s) => {
  s.towns.remove(town);
});

const setFeel = handler<{ feel: Feel }, State>(({ feel }, s) => {
  s.feel = feel;
});

const setRain = handler<{ rain: boolean }, State>(({ rain }, s) => {
  s.rain = rain;
});

const useForecast = handler<void, State>((_, s) => {
  s.feel = undefined;
});

const wash = handler<{ garment: Garment; washing: boolean }, State>(
  ({ garment, washing }) => {
    garment.washing = washing;
  },
);

/** Fades the clothes while the page still waits for the weather. */
function lineStyle(waiting: boolean): string {
  return "display:flex;flex-wrap:wrap;margin:0;padding:0;transition:opacity 0.3s;" +
    (waiting ? "opacity:0.4" : "opacity:1");
}

export default pattern((s: PatternState<State>) => {
  // The first town stands in for a choice. There is none in an empty list.
  const town = s.town ?? s.towns.at(0);

  // The request goes out when somebody looks at the page. Without an address
  // nothing is sent, as for a person who says how it feels.
  const answer = fetchText({
    sink: "weather",
    url: s.feel === undefined && town !== undefined
      ? forecastPath(town)
      : undefined,
    // The stored answer is used for 15 minutes. Then the page asks again.
    freshness_interval_ms: 900_000,
  });
  const reading = answer.result !== undefined
    ? readForecast(answer.result)
    : undefined;

  // `readForecast` fails if the answer is not a forecast.
  const unreadable = isUnavailable(reading);
  const forecast = unreadable ? undefined : reading;
  const problem = unreadable ? "Decode" : answer.error;

  // Without an answer the page assumes a mild, dry day and says so.
  const degrees = s.feel !== undefined
    ? degreesOf(s.feel)
    : Math.round(forecast?.current.apparent_temperature ?? 15);
  const chance = forecast?.daily.precipitation_probability_max[0] ?? 0;
  const rain = s.feel !== undefined ? s.rain : chance >= 40;
  const chosen = outfit(s.clothes, degrees, rain);

  // A view can map over a stored list, but not over what a function returns.
  const today = s.clothes
    .filter((garment) => chosen.includes(garment))
    .toSorted((a, b) => placeOf(a.kind) - placeOf(b.kind));

  const inTheWash = s.clothes.filter((garment) =>
    garment.washing === true && !garment.gone
  );

  const feels: Feel[] = ["freezing", "cold", "mild", "warm", "hot"];
  return {
    waiting: answer.pending,
    problem,
    town: town?.name,
    degrees,
    rain,
    today: today.map((garment) => garment.name),
    chooseTown: chooseTown(s),
    addTown: addTown(s),
    removeTown: removeTown(s),
    setFeel: setFeel(s),
    setRain: setRain(s),
    useForecast: useForecast(s),
    wash: wash(s),
    [TITLE]: "What to wear",
    [UI]: (
      <cf-theme theme={{ accentColor: { light: "#a8503a", dark: "#f0a58c" } }}>
        <div style="display:grid;gap:2rem;width:100%;max-width:56rem;box-sizing:border-box;margin:0 auto;padding:2rem 1rem">
          <header style="display:grid;gap:0.5rem">
            <h1 style="margin:0;font-size:1rem;color:var(--cf-theme-color-text-muted)">
              What to wear today
            </h1>
            <p role="status" style="margin:0;font-size:1.5rem;font-weight:600">
              {s.feel !== undefined
                ? `You say it is ${s.feel}${s.rain ? " and raining" : ""}.`
                : answer.pending
                ? `Asking for the weather in ${town?.name ?? "your town"}…`
                : forecast !== undefined
                ? `${
                  town?.name ?? "Your town"
                } feels like ${degrees}° today, and the chance of rain is ${chance}%.`
                : "These clothes suit a mild, dry day."}
            </p>
            {s.feel === undefined && problem !== undefined && (
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                {explain(problem)} Say below how it feels outside.
              </p>
            )}
            {s.feel === undefined && town === undefined && (
              <p style="margin:0;color:var(--cf-theme-color-text-muted)">
                There is no town to ask about. Add one below, or say how it
                feels outside.
              </p>
            )}
            {forecast !== undefined && (
              <small>
                <a
                  href="https://open-meteo.com/"
                  style="color:var(--cf-theme-color-text-muted)"
                >
                  Weather data by Open-Meteo.com
                </a>
              </small>
            )}
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
              {s.towns.map((each) => (
                <cf-button
                  variant={each === town ? "solid" : "outline"}
                  aria-pressed={each === town}
                  onClick={() => chooseTown(s)({ town: each })}
                >
                  {each.name}
                </cf-button>
              ))}
            </div>
          </header>

          <ul style={lineStyle(answer.pending)}>
            {today.map((garment) => (
              <li style="display:flex;flex-direction:column;align-items:center;gap:0.25rem;flex:1 1 7rem;border-top:3px solid var(--cf-theme-color-text-muted);padding-bottom:1rem;text-align:center">
                <svg
                  viewBox="0 0 64 70"
                  width="104"
                  height="114"
                  aria-hidden="true"
                >
                  <path d="M30 0h4v9h-4z" fill="#b98b5a" />
                  <g transform="translate(0 5)">
                    <path
                      d={outline(garment.kind)}
                      fill={garment.color}
                      stroke="currentColor"
                      strokeWidth="1.5"
                      strokeLinejoin="round"
                    />
                  </g>
                </svg>
                <strong>{garment.name}</strong>
                <cf-button
                  variant="ghost"
                  size="sm"
                  aria-label={`Wash ${garment.name}`}
                  onClick={() =>
                    wash(s)({ garment, washing: true })}
                >
                  Needs a wash
                </cf-button>
              </li>
            ))}
          </ul>

          <section style="display:grid;gap:0.75rem">
            <h2 style="margin:0;font-size:1rem">How does it feel outside?</h2>
            <div style="display:flex;flex-wrap:wrap;gap:0.5rem;align-items:center">
              {feels.map((feel) => (
                <cf-button
                  variant={s.feel === feel ? "solid" : "outline"}
                  color={s.feel === feel ? "primary" : "neutral"}
                  aria-pressed={s.feel === feel}
                  onClick={() => setFeel(s)({ feel })}
                >
                  {feel}
                </cf-button>
              ))}
              {s.feel !== undefined && (
                <cf-button
                  variant={s.rain ? "solid" : "outline"}
                  color={s.rain ? "primary" : "neutral"}
                  aria-pressed={s.rain}
                  onClick={() => setRain(s)({ rain: !s.rain })}
                >
                  and raining
                </cf-button>
              )}
              {s.feel !== undefined && (
                <cf-button variant="ghost" onClick={useForecast(s)}>
                  Use the forecast
                </cf-button>
              )}
            </div>
          </section>

          {inTheWash.length > 0 && (
            <section style="display:grid;gap:0.75rem">
              <h2 style="margin:0;font-size:1rem">In the wash</h2>
              <div style="display:flex;flex-wrap:wrap;gap:0.5rem">
                {inTheWash.map((garment) => (
                  <cf-button
                    variant="outline"
                    onClick={() => wash(s)({ garment, washing: false })}
                  >
                    {garment.name} is clean
                  </cf-button>
                ))}
              </div>
            </section>
          )}

          <Wardrobe clothes={s.clothes} />

          <section style="display:grid;gap:0.75rem">
            <h2 style="margin:0;font-size:1rem">Towns</h2>
            <ul style="display:grid;grid-template-columns:repeat(auto-fill, minmax(15rem, 1fr));gap:0 2rem;margin:0;padding:0">
              {s.towns.map((each) => (
                <li style="display:flex;align-items:center;gap:0.5rem">
                  <span style="flex:1">
                    {each.name}{" "}
                    <small style="color:var(--cf-theme-color-text-muted)">
                      {each.latitude}, {each.longitude}
                    </small>
                  </span>
                  {each === s.town && (
                    // Only the chosen town has it, so a second quick press
                    // cannot remove the town that moves up.
                    <cf-button
                      variant="ghost"
                      size="sm"
                      aria-label={`Remove ${each.name}`}
                      onClick={() => removeTown(s)({ town: each })}
                    >
                      Remove
                    </cf-button>
                  )}
                </li>
              ))}
            </ul>
            <cf-message-input
              aria-label="Town with coordinates"
              placeholder="Porto 41.15 -8.61"
              buttonText="Add"
              oncf-send={(e) => addTown(s)({ text: e.message })}
            />
          </section>
        </div>
      </cf-theme>
    ),
  };
});
