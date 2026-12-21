/** Disposable Chrome and build helpers for the client integration suite. */

import { fromFileUrl, join } from "@std/path";
import type { Page } from "playwright-core";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { localSessions } from "../demo/session.ts";
import { testBinDir } from "../scripts/native-fixture.ts";

export type { Page, WebSocketRoute } from "playwright-core";

/** The member's unit tests run without subprocesses. The full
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
  headless = true,
) {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Playwright reads the process environment when imported, outside the unit runner’s grants.
  const { chromium } = await import("playwright-core");
  const browser = await chromium.launch({
    channel: "chrome",
    headless,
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

/**
 * Launches a fresh WebKit process and context, the engine of the native
 * client's web views, always draining the driver.
 */
export async function webkit(run: (page: Page) => Promise<void>) {
  // deno-lint-ignore cf-imports/no-inline-module-import -- Playwright reads the process environment when imported, outside the unit runner’s grants.
  const { webkit } = await import("playwright-core");
  const browser = await webkit.launch({ headless: true });
  try {
    const page = await (await browser.newContext()).newPage();
    page.on("pageerror", (error) => console.error(error));
    await run(page);
  } finally {
    await browser.close();
  }
}

/**
 * Whether Playwright has finished installing a browser whose directory
 * starts with `name`, in its platform's cache or in
 * `PLAYWRIGHT_BROWSERS_PATH`.
 */
export function playwrightInstalled(name: string) {
  // Playwright's own choice of cache for each platform. Browsers kept in
  // the package itself, `0`, are left to the launch to report.
  const configured = Deno.env.get("PLAYWRIGHT_BROWSERS_PATH");
  if (configured === "0") return true;
  const home = Deno.env.get("HOME") ?? "";
  const cache = configured ??
    (Deno.build.os === "darwin"
      ? home + "/Library/Caches/ms-playwright"
      : Deno.build.os === "windows"
      ? (Deno.env.get("LOCALAPPDATA") ?? "") + "/ms-playwright"
      : (Deno.env.get("XDG_CACHE_HOME") ?? home + "/.cache") +
        "/ms-playwright");
  try {
    return [...Deno.readDirSync(cache)].some((entry) =>
      entry.isDirectory && entry.name.startsWith(name + "-") &&
      [...Deno.readDirSync(cache + "/" + entry.name)].some((file) =>
        file.name === "INSTALLATION_COMPLETE"
      )
    );
  } catch (error) {
    if (error instanceof Deno.errors.NotFound) return false;
    throw error;
  }
}

/** Gives this isolated tab one development key on the fixture's origin. */
export async function bindFixture(
  page: Page,
  url: string,
  credentials: string,
) {
  await page.addInitScript(({ origin, value }) => {
    if (location.origin === origin) {
      sessionStorage.setItem("row-fixture", value);
    }
  }, { origin: new URL(url).origin, value: credentials });
}

/** Builds the startup module with the same exports as the browser shell. */
export async function browserWasm() {
  const path = await Deno.makeTempFile({ suffix: ".wasm" });
  try {
    await run(
      "bash",
      ["wasm/build-browser.sh", path],
      new URL("runtime/core/", root),
    );
    return await Deno.readFile(path);
  } finally {
    await Deno.remove(path);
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

/**
 * The `cf` a test runs: the prebuilt one in `CF_TEST_BIN_DIR`, or else the
 * one Cargo builds from this checkout in its debug profile.
 */
export async function cliBinary(): Promise<string> {
  if (!Deno.env.has("CF_TEST_BIN_DIR")) {
    const core = new URL("runtime/core/", root);
    await run("cargo", ["build", "--locked", "--bin", "cf"], core);
  }
  return join(testBinDir(), "cf");
}

/** Packages the shell's assets from this checkout into `out`. */
export async function packagedAssets(out: string): Promise<string> {
  const build = await runDenoCommandWithTemporaryLock({
    root: fromFileUrl(root),
    args: (lock) => [
      "run",
      "-A",
      "--frozen",
      "--lock",
      lock,
      "runtime/shell/scripts/row-assets.ts",
      "--out",
      out,
    ],
  });
  if (!build.success) throw new Error(new TextDecoder().decode(build.stderr));
  return out;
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

/** Runs a shell on a fresh loopback port until the visit finishes. */
export async function withShell(
  args: string[],
  visit: (local: string) => Promise<void>,
  env?: Record<string, string>,
) {
  return await withServer(
    Deno.execPath(),
    ["run", "--frozen", "-A", ...args],
    visit,
    env,
  );
}

/** Visits the loopback port announced by a native server or development shell. */
export async function withServer(
  command: string | URL,
  args: string[],
  visit: (local: string) => Promise<void>,
  env?: Record<string, string>,
) {
  // External fidelity probes select a number of development viewers. Keep
  // their private signing keys here and start the same signed binary.
  if (args[0] === "--dev-principals") {
    const config = JSON.parse(await Deno.readTextFile(args[2]));
    // deno-lint-ignore cf-imports/no-inline-module-import -- Load the native fixture builder only for development probes.
    const { provision } = await import("../demo/serve.ts");
    await using resources = new AsyncDisposableStack();
    const dir = config.data_dir;
    const { child, signers, ids } = await provision(
      resources,
      [{ dir }],
      dir,
      command,
    );
    localSessions.set(child.native, {
      origin: child.native + "/spaces/" + ids[0],
      signers,
    });
    try {
      await visit(new URL(child.native).host);
    } finally {
      localSessions.delete(child.native);
    }
    return;
  }
  const child = new Deno.Command(command, {
    cwd: root,
    env,
    args,
    stderr: "piped",
    stdout: "null",
  }).spawn();
  const ready = Promise.withResolvers<string>();
  let log = "";
  const drain = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
    new WritableStream({
      write(chunk) {
        log += chunk;
        const match =
          /(?:Row shell|Compiled-row server) listening on (127\.0\.0\.1:\d+)\n/
            .exec(
              log,
            );
        if (match) ready.resolve(match[1]);
      },
      close() {
        ready.reject(new Error(log));
      },
    }),
  );
  try {
    await visit(await ready.promise);
  } catch (error) {
    console.error(log);
    throw error;
  } finally {
    if (log.includes("listening on")) child.kill("SIGTERM");
    await Promise.all([child.status, drain]);
  }
}

/** The live shell fixture owns a temporary directory and the deployment seed.
 * Forward only the listener and asset settings to the signed directory. */
export async function withShellDirectory(
  command: string | URL,
  args: string[],
  visit: (local: string) => Promise<void>,
  env: Record<string, string>,
) {
  const path = args.at(-1)!;
  const { listen, static_dir, server } = JSON.parse(
    await Deno.readTextFile(path),
  );
  const data_dir = path.slice(0, path.lastIndexOf("/"));
  const policy = data_dir + "/creation.json";
  const { creators, invitation_lifetime_ms, invitation_by_secret } = JSON.parse(
    await Deno.readTextFile(policy),
  );
  await Deno.writeTextFile(
    policy,
    JSON.stringify({ creators, invitation_lifetime_ms, invitation_by_secret }),
  );
  await Deno.writeTextFile(
    path,
    JSON.stringify({ listen, static_dir, server, data_dir }),
  );
  await withServer(command, args, visit, env);
}
