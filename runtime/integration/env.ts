/** Shared environment for integration tests and their browser fixtures. */

/** Selects the compiled row shell for browser integration suites. */
export const ROW_ENGINE = Deno.permissions.querySync({
      name: "env",
      variable: "CF_INTEGRATION_ENGINE",
    }).state === "granted" && Deno.env.get("CF_INTEGRATION_ENGINE") === "row";

/** Existing server to leave running when the suite closes. */
export const ROW_SERVER = ROW_ENGINE ? Deno.env.get("CF_SERVER") : undefined;

/** Uses a dedicated test port unless an existing loopback deployment is selected. */
function rowOrigin(): string {
  const port = Deno.env.get("CF_TEST_PORT") ?? "8270";
  const url = new URL(
    ROW_SERVER ?? `ws://127.0.0.1:${port}`,
  );
  if (
    !["ws:", "http:"].includes(url.protocol) || url.hostname !== "127.0.0.1" ||
    !url.port || ["8090", "8000", "5173"].includes(url.port) ||
    url.href !== url.origin + "/"
  ) {
    throw new Error("Expected a loopback row server on an offset port");
  }
  return "http://" + url.host;
}

// Server URL. Defaults to `http://localhost:8000`
export const API_URL = ensureTrailing(
  ROW_ENGINE ? rowOrigin() : Deno.env.get("API_URL") ?? "http://localhost:8000",
);

// Frontend URL. Defaults to `API_URL`.
// Only needs to differ from `API_URL` when running
// integration tests via a dev shell build
// e.g. `http://localhost:5173`.
export const FRONTEND_URL = ensureTrailing(
  ROW_ENGINE ? API_URL : Deno.env.get("FRONTEND_URL") ?? API_URL,
);

/** Whether shell test browsers run headlessly; defaults to `true`. */
export const HEADLESS = envToBool(Deno.env.get("HEADLESS") || "1");

// Pipe browser console output to the test runner's console.
export const PIPE_CONSOLE = envToBool(Deno.env.get("PIPE_CONSOLE"));

function ensureTrailing(value: string): string {
  return value.substr(-1) === "/" ? value : `${value}/`;
}

function envToBool(value?: string): boolean {
  return value ? (value === "true" || value === "1") : false;
}
