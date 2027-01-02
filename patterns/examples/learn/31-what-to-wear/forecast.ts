/**
 * The question to the weather service and the shape of its answer.
 *
 * A pattern names a service, and the person who runs the server decides what is
 * behind the name. This question fits Open-Meteo, so the `server.json` of a
 * deployment can have this entry:
 *
 *     "services": {
 *       "weather": {
 *         "kind": "http",
 *         "address": "https://api.open-meteo.com/",
 *         "recipient": "deployment"
 *       }
 *     }
 *
 * The free service is for non-commercial use, and its license asks for the
 * credit that the page shows under the weather.
 */

import type { Default } from "@commonfabric/pattern-language";

/** A town, with its coordinates as they stand in the address of a request. */
export interface Town {
  name: string;
  latitude: string;
  longitude: string;
}

/** The towns that a new page starts with. */
export type Towns = Default<Town[], [
  { name: "Lisbon"; latitude: "38.72"; longitude: "-9.14" },
  { name: "Oslo"; latitude: "59.91"; longitude: "10.75" },
  { name: "Chicago"; latitude: "41.88"; longitude: "-87.63" },
  { name: "Nairobi"; latitude: "-1.29"; longitude: "36.82" },
]>;

/** The fields that the page uses. */
export interface Forecast {
  /** What the air feels like now, in °C. */
  current: { apparent_temperature: number };

  /** One number for each day, here only for today. */
  daily: { precipitation_probability_max: number[] };
}

export function forecastPath(town: Town): string {
  return `/v1/forecast?latitude=${town.latitude}&longitude=${town.longitude}` +
    "&current=apparent_temperature&daily=precipitation_probability_max" +
    "&forecast_days=1&timezone=auto";
}

/**
 * Takes the forecast out of the answer. `JSON.parse` checks it against the
 * declared type and leaves out the other fields that the service sends.
 */
export function readForecast(text: string): Forecast {
  const forecast: Forecast = JSON.parse(text);
  return forecast;
}

/** Turns the name of a failure into something a person can use. */
export function explain(error: string): string {
  if (error === "MissingService") {
    return "This server has no weather service.";
  }
  return "No forecast arrived. The page asks again in a few minutes.";
}
