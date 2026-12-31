/** Disposable Chrome and build helpers for the client integration suite. */

import { expect } from "@std/expect";
import { fromFileUrl, join } from "@std/path";
import type { Locator, Page } from "playwright-core";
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
    try {
      await run(page);
    } catch (error) {
      // The error of a wait does not say what the page showed instead.
      const body = page.locator("body");
      console.error(await body.ariaSnapshot({ timeout: 1000 }).catch(String));
      throw error;
    }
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

/**
 * Requires one attribution in `scope`: the byline that the label gives, and
 * the nickname that the author chose. The author sees "You". Anyone else sees
 * a name for the author's principal.
 */
export async function checkAuthor(
  scope: Locator,
  label: string,
  nickname: string,
  own: boolean,
) {
  const byline = scope.getByRole("note", { name: label, exact: true });
  // The component draws the name in its shadow root.
  const drawn = byline.locator("bdi").filter({ hasText: /\S/ });
  await drawn.waitFor();
  const name = await drawn.innerText();
  if (own) expect(name).toBe("You");
  else {
    expect(["You", "Your agent", "Unknown author", "Multiple authors"])
      .not.toContain(name);
    expect(name).not.toBe(nickname);
  }
  await scope.getByText("Nickname: " + nickname, { exact: true }).first()
    .waitFor();
}

/** Builds the startup module with the same exports as the browser shell. */
export async function browserWasm() {
  // The build also writes the names of the functions beside the module.
  const dir = await Deno.makeTempDir();
  try {
    const path = join(dir, "browser.wasm");
    await run(
      "bash",
      ["wasm/build-browser.sh", path],
      new URL("runtime/core/", root),
    );
    return await Deno.readFile(path);
  } finally {
    await Deno.remove(dir, { recursive: true });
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
