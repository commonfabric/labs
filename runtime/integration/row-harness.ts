/**
 * Owns a loopback row deployment for the browsers in one integration suite.
 * Each test identity names one fresh key file across spaces and browsers.
 */

import { join, resolve } from "@std/path";

import { type DID, type Identity, isDID } from "@commonfabric/identity";
import type { ACL } from "@commonfabric/memory/acl";
import type { AppView } from "@commonfabric/navigation";
import {
  encodeAddressComponent,
  parseAddressStrict,
} from "@commonfabric/row-client/address";

import { API_URL, PIPE_CONSOLE, ROW_ENGINE, ROW_SERVER } from "./env.ts";
import type { Page } from "./page.ts";
import { waitForCondition } from "./utils.ts";

const root = resolve(import.meta.dirname!, "../..");
const server = new URL(ROW_ENGINE ? API_URL : "about:blank");
const users = new Map<string, Promise<{ key: string; did: DID }>>();
const homes = new Map<DID, Promise<unknown>>();
const locks = new Map<DID, string>();
let directory: string | undefined;
let browsers = 0;
let deployment: AsyncDisposableStack | undefined;

/** Resolves the prebuilt artifacts independently of the test's working directory. */
function target() {
  return Deno.env.get("CF_ROW_TARGET") ?? join(root, "runtime/core/target");
}

/** Runs only the prebuilt CLI. Each invocation returns one JSON receipt. */
async function command(args: string[], confirm = false) {
  const child = new Deno.Command(join(target(), "debug/cf-row"), {
    args,
    cwd: root,
    clearEnv: true,
    stdin: confirm ? "piped" : "null",
    stdout: "piped",
    stderr: "piped",
  }).spawn();
  if (confirm) {
    const writer = child.stdin.getWriter();
    await writer.write(new TextEncoder().encode("yes\n"));
    await writer.close();
  }
  const { success, stdout, stderr } = await child.output();
  const output = new TextDecoder().decode(stdout);
  if (!success) {
    throw new Error(
      `cf-row ${args.join(" ")} failed: ${output}${
        new TextDecoder().decode(stderr)
      }`,
    );
  }
  const receipt = JSON.parse(output);
  if (receipt.status !== (args[0] === "keygen" ? "identity" : "committed")) {
    throw new Error(`Unexpected row receipt: ${output}`);
  }
  return receipt;
}

/** Shares one server until the last participating browser closes. */
export async function acquireRowServer() {
  if (!deployment) {
    await using resources = new AsyncDisposableStack();
    const dir = await Deno.makeTempDir({ prefix: "integration-row-" });
    resources.defer(() => Deno.remove(dir, { recursive: true }));
    if (!ROW_SERVER) {
      const data = join(dir, "data");
      await command([
        "init",
        data,
        "--listen",
        server.host,
        "--any-creator-limit",
        "8",
      ]);
      const child = new Deno.Command(join(target(), "debug/cf-row"), {
        args: ["serve", data, "--assets", join(target(), "row-assets")],
        clearEnv: true,
        stderr: "piped",
        stdout: "null",
      }).spawn();
      const ready = Promise.withResolvers<void>();
      let log = "";
      const drain = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
        new WritableStream({
          write(chunk) {
            if (PIPE_CONSOLE) console.error(chunk.trim());
            log = (log + chunk).slice(-8192);
            if (log.includes(`listening on ${server.host}\n`)) ready.resolve();
          },
          close() {
            ready.reject(new Error(`cf-row exited before listening: ${log}`));
          },
        }),
      );
      drain.catch(ready.reject);
      resources.defer(async () => {
        try {
          child.kill("SIGTERM");
        } catch (error) {
          if (!(error instanceof Deno.errors.NotFound)) throw error;
        } finally {
          await Promise.all([child.status, drain]);
        }
      });
      await ready.promise;
      console.log(`Row server ${server.host} (PID ${child.pid})`);
    }
    directory = dir;
    deployment = resources.move();
  }
  browsers++;
  return async () => {
    if (--browsers !== 0) return;
    const resources = deployment;
    deployment = undefined;
    directory = undefined;
    users.clear();
    homes.clear();
    locks.clear();
    await resources?.disposeAsync();
  };
}

/** Allocates the same principal even when a grant precedes browser sign-in. */
function user(id: string) {
  if (!directory) {
    throw new Error("Row setup requires a bound ShellIntegration suite");
  }
  const known = users.get(id);
  if (known) return known;
  const key = join(directory, crypto.randomUUID() + ".key");
  const generated = command(["keygen", key]).then(({ did }) => {
    if (!isDID(did)) throw new Error("Missing row principal");
    return { key, did };
  });
  users.set(id, generated);
  return generated;
}

/** Sends a signed operation using the test identity's own journal. */
async function run(identity: Identity, ...args: string[]) {
  const { key } = await user(identity.did());
  const confirm = args[0] === "grant";
  return await command([
    "--server",
    "ws://" + server.host,
    "--key",
    key,
    "--journal-dir",
    key + ".journal",
    ...(confirm ? ["--confirm-stdin"] : []),
    ...args,
  ], confirm);
}

/** Creates an owned space and grants the requested test principals access. */
export async function createRowSpace(
  identity: Identity,
  grants: ACL = {},
): Promise<DID> {
  // The directory opens browser subscriptions through the space root.
  // Reserve its lineage at genesis and give the first save that same lock.
  const lineage = crypto.getRandomValues(new Uint8Array(32)).toHex();
  const { address } = await run(identity, "create", "--root", lineage);
  const { space } = parseAddressStrict(address);
  if (!isDID(space)) throw new Error("Missing row space");
  // Keep the pattern compiler off the legacy browser setup path.
  // deno-lint-ignore cf-imports/no-inline-module-import
  const { createPlanLock, serializePlanLock } = await import(
    "@commonfabric/pattern-compiler"
  );
  const lock = join(directory!, lineage + ".lock");
  await Deno.writeTextFile(lock, serializePlanLock(createPlanLock(lineage)));
  locks.set(space, lock);
  for (const [id, role] of Object.entries(grants)) {
    if (id === identity.did()) continue;
    if (!isDID(id) || !role) {
      throw new Error("Expected a named row test member");
    }
    const { did } = await user(id);
    await run(
      identity,
      "grant",
      address,
      did,
      { READ: "reader", WRITE: "writer", OWNER: "owner" }[role],
    );
  }
  return space;
}

/** Installs a rebuilt entry and returns the instance ID for a piece view. */
export async function installRowPattern(
  identity: Identity,
  space: DID,
  entry: string,
): Promise<string> {
  const base = `cf://${server.host}/${space}`;
  const lock = locks.get(space);
  if (!lock) throw new Error("Expected a fresh row test space");
  const { lineage } = await run(
    identity,
    "save",
    base,
    join(root, "patterns-row", entry),
    "--first",
    "--lock",
    lock,
    "--update-lock",
  );
  const { instance } = await run(
    identity,
    "instantiate",
    base,
    lineage,
    "--root",
  );
  locks.delete(space);
  if (!instance?.startsWith(base + "/")) {
    throw new Error("Missing row instance");
  }
  return instance.slice(base.length + 1);
}

/** Navigates to an installed instance and links a device through the shell dialog. */
export async function gotoRow(page: Page, view: AppView, identity?: Identity) {
  if (!ROW_ENGINE || !identity) {
    throw new Error("Row navigation requires a test identity");
  }
  const { key, did } = await user(identity.did());
  if (!homes.has(did)) {
    homes.set(
      did,
      run(identity, "home", "setup", "patterns-row/system/home/main.tsx"),
    );
  }
  await homes.get(did);
  let address: string;
  if ("builtin" in view && view.builtin === "home") {
    address = `cf://${server.host}/${did}/~root`;
  } else if (
    "spaceDid" in view &&
    Object.keys(view).every((k) => k === "spaceDid" || k === "pieceId")
  ) {
    address = `cf://${server.host}/${view.spaceDid}/${view.pieceId ?? "~root"}`;
  } else {
    throw new Error(`Unsupported row view: ${JSON.stringify(view)}`);
  }
  const path = "/row/" + encodeAddressComponent(parseAddressStrict(address));
  const url = new URL(path, server).href;
  const bindings = page.astralPage.unsafelyGetCelestialBindings();
  // Switching principals drops the prior device before the new document boots.
  const linked = await page.evaluate((origin: string) => {
    if (location.origin !== origin) return null;
    return JSON.parse(localStorage.getItem("cf.row.device.v1") ?? "null")
      ?.principal ?? null;
  }, { args: [server.origin] });
  if (linked && linked !== did) {
    await bindings.Storage.clearDataForOrigin({
      origin: server.origin,
      storageTypes: "local_storage",
    });
  }
  await page.goto(url, { waitUntil: "load" });
  if (await page.evaluate(() => location.href) !== url) {
    throw new Error("The row shell left the requested address before sign-in");
  }
  if (linked !== did) {
    const selector = 'input[type="file"][aria-label="Identity key file"]';
    await waitForCondition(
      page,
      (_probe, selector) => !!document.querySelector(selector + ", body > p"),
      { args: [selector], events: ["load"] },
    );
    const { root } = await bindings.DOM.getDocument({});
    const { nodeId } = await bindings.DOM.querySelector({
      nodeId: root.nodeId,
      selector,
    });
    if (!nodeId) {
      throw new Error(
        `Row sign-in failed: ${await page.evaluate(() =>
          document.body.innerText
        )}`,
      );
    }
    await bindings.DOM.setFileInputFiles({ nodeId, files: [key] });
  }
  await waitForCondition(
    page,
    () => !!document.querySelector("main > *, body > p"),
    { events: ["change", "load"] },
  );
  const state = await page.evaluate(() => ({
    principal: JSON.parse(localStorage.getItem("cf.row.device.v1") ?? "null")
      ?.principal,
    path: location.pathname,
    text: document.querySelector("main")?.innerText.slice(0, 160),
    error: document.querySelector("body > p")?.textContent,
  }));
  if (
    state.principal !== did || state.path !== path || state.error ||
    state.text === undefined
  ) {
    throw new Error(
      `Row shell did not mount ${address}: ${JSON.stringify(state)}`,
    );
  }
  console.log(
    `Row shell mounted ${address} as ${did}: ${JSON.stringify(state.text)}`,
  );
}
