/** Disposable Chrome and build helpers for the row-client integration suite. */

import type { Page } from "playwright-core";

/** The member's unit-test command grants only Cargo execution. The full
 * integration command uses deno test -A and must have a working browser. */
export const unitOnly =
  Deno.permissions.querySync({ name: "run", command: "deno" }).state !==
    "granted";

/** Workspace root, including when the member task starts in the package. */
export const root = new URL("../../../", import.meta.url);

/** Launches a fresh Chrome process and profile, always draining the driver. */
export async function chrome(
  run: (page: Page) => Promise<void>,
  args: string[] = [],
) {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Playwright reads the process environment when imported, outside the unit runner’s grants.
  const { chromium } = await import("playwright-core");
  const browser = await chromium.launch({
    channel: "chrome",
    headless: true,
    args: ["--use-mock-keychain", "--password-store=basic", ...args],
  });
  try {
    const context = await browser.newContext();
    const page = await context.newPage();
    page.on("pageerror", (error) => console.error(error));
    await run(page);
  } finally {
    await browser.close();
  }
}

/** Runs one command, forwarding failures to the test. */
export async function run(
  cmd: string,
  args: string[],
  cwd = root,
  stdin?: unknown,
) {
  const child = new Deno.Command(cmd, {
    cwd,
    args,
    stdout: "piped",
    stderr: "piped",
    stdin: stdin === undefined ? "null" : "piped",
  }).spawn();
  if (stdin !== undefined) {
    const writer = child.stdin.getWriter();
    await writer.write(new TextEncoder().encode(JSON.stringify(stdin)));
    await writer.close();
  }
  const result = await child.output();
  if (!result.success) throw new Error(new TextDecoder().decode(result.stderr));
  return new TextDecoder().decode(result.stdout);
}

/** Serves a temporary origin so WebCrypto is available in Chrome. */
export async function serve(
  handler: (request: Request) => Response | Promise<Response>,
  visit: (origin: string) => Promise<void>,
) {
  const server = Deno.serve(
    { hostname: "127.0.0.1", port: 0, onListen() {} },
    handler,
  );
  try {
    await visit("http://127.0.0.1:" + server.addr.port);
  } finally {
    await server.shutdown();
  }
}
