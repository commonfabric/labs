/** Shared environment for integration tests and their browser fixtures. */

/** Selects the compiled row shell for browser integration suites. */
export const ROW_ENGINE = Deno.permissions.querySync({
      name: "env",
      variable: "CF_INTEGRATION_ENGINE",
    }).state === "granted" && Deno.env.get("CF_INTEGRATION_ENGINE") === "row";

/** Existing server to leave running when the suite closes. */
export const ROW_SERVER = ROW_ENGINE
  ? Deno.env.get("CF_ROW_SERVER")
  : undefined;

/** Uses a dedicated test port unless an existing loopback deployment is selected. */
function rowOrigin(): string {
  const port = Deno.env.get("CF_ROW_TEST_PORT") ?? "8270";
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

// A legacy space name, for a test meant to target a space that already exists
// rather than one it creates. A legacy name resolves to the DID the old
// name-based derivation produced, and opening it creates nothing, so the space
// must already exist. Unset by default: a test that wants a space of its own
// creates one with `createTestSpace`, and addresses it by DID.
export const SPACE_NAME: string | undefined = Deno.env.get("SPACE_NAME");

// Number of concurrent browser profiles for multi-browser CFC tests.
// Defaults to 2 (the minimum that exercises per-user isolation + shared-state
// liveness). Raise it — e.g. `CFC_BROWSER_PROFILE_COUNT=4` — to amplify
// cross-browser sync contention when reproducing dual-browser slowness.
export const CFC_BROWSER_PROFILE_COUNT = (() => {
  const raw = Number(Deno.env.get("CFC_BROWSER_PROFILE_COUNT"));
  return Number.isInteger(raw) && raw >= 2 ? raw : 2;
})();

function ensureTrailing(value: string): string {
  return value.substr(-1) === "/" ? value : `${value}/`;
}

function envToBool(value?: string): boolean {
  return value ? (value === "true" || value === "1") : false;
}
