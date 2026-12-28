/**
 * Owns a loopback row deployment for the browsers in one integration suite.
 * Each test identity names one fresh key file across spaces and browsers.
 */

import { join, resolve } from "@std/path";

import { parseAddressStrict, rowPath } from "@commonfabric/client/address";
import { type DID, type Identity, isDID } from "@commonfabric/identity";
import type { AppView } from "@commonfabric/navigation";
import {
  emptyPlanLockForTestingOnly as emptyPlanLock,
  type PlanLock,
} from "@commonfabric/pattern-language/for-testing-only";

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
  return Deno.env.get("CF_TARGET") ?? join(root, "runtime/core/target");
}

/** Runs only the prebuilt CLI. Each invocation returns one JSON receipt. */
async function command(
  args: string[],
  confirm = false,
  expected = "committed",
) {
  const cli = join(target(), "debug/cf");
  const child = new Deno.Command(confirm ? "python3" : cli, {
    args: confirm
      ? [join(root, "runtime/core/tests/terminal_input.py"), cli, ...args]
      : args,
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
      `cf ${args.join(" ")} failed: ${output}${
        new TextDecoder().decode(stderr)
      }`,
    );
  }
  const receipt = JSON.parse(output);
  if (receipt.status !== (args[0] === "keygen" ? "identity" : expected)) {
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
      const child = new Deno.Command(join(target(), "debug/cf"), {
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
            ready.reject(new Error(`cf exited before listening: ${log}`));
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
  return await command(
    await signedArgs(identity, args),
    args[0] === "grant",
    args[0] === "read" ? "first" : "committed",
  );
}

/** Selects the same principal for one-shot commands and subscriptions. */
async function signedArgs(identity: Identity, args: string[]) {
  const { key } = await user(identity.did());
  return [
    "--server",
    "ws://" + server.host,
    "--key",
    key,
    "--journal-dir",
    key + ".journal",
    ...(args[0] === "grant" ? ["--confirm-stdin"] : []),
    ...args,
  ];
}

/** Creates an owned space and grants the requested test principals access. */
export async function createRowSpace(
  identity: Identity,
  grants: Record<string, "READ" | "WRITE" | "OWNER"> = {},
): Promise<DID> {
  // The directory opens browser subscriptions through the space root.
  // Reserve its lineage at genesis and give the first save that same lock.
  const lineage = crypto.getRandomValues(new Uint8Array(32)).toHex();
  const { address } = await run(identity, "create", "--root", lineage);
  const { space } = parseAddressStrict(address);
  if (!isDID(space)) throw new Error("Missing row space");
  const lock = join(directory!, lineage + ".lock");
  await Deno.writeTextFile(lock, emptyPlanLock(lineage));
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

/** Installs a rebuilt entry or integration fixture for a piece view. */
export async function installRowPattern(
  identity: Identity,
  space: DID,
  entry: string,
): Promise<string> {
  const path = entry === "integration/fixtures/cf-checkbox-disabled.tsx"
    ? "examples/cf-checkbox-disabled/main.tsx"
    : entry;
  return (await installRoot(identity, space, path)).id;
}

/** Installs a root with an optional initial binding for direct writes. */
async function installRoot(
  identity: Identity,
  space: DID,
  entry: string,
  initial?: { field: string; value: number },
) {
  const base = `cf://${server.host}/${space}`;
  const lock = locks.get(space);
  if (!lock) throw new Error("Expected a fresh row test space");
  const { lineage } = await run(
    identity,
    "save",
    base,
    join(root, "patterns", entry),
    "--first",
    "--lock",
    lock,
    "--update-lock",
  );
  // A default alone leaves no binding for the admin bind operation to replace.
  let input: number | undefined;
  const bindings: string[] = [];
  if (initial) {
    const plan: PlanLock = JSON.parse(await Deno.readTextFile(lock));
    const matches = Object.entries(plan.exports.active).filter(([key]) =>
      key.startsWith("input:") && key.endsWith("." + initial.field)
    );
    if (matches.length !== 1) throw new Error("Expected one row input");
    input = matches[0][1];
    bindings.push("--bindings", JSON.stringify({ [input]: initial.value }));
  }
  const { instance } = await run(
    identity,
    "instantiate",
    base,
    lineage,
    "--root",
    ...bindings,
  );
  locks.delete(space);
  if (typeof instance !== "string" || !instance.startsWith(base + "/")) {
    throw new Error("Missing row instance");
  }
  return {
    base,
    instance,
    lineage,
    id: instance.slice(base.length + 1),
    input,
  };
}

/** Invokes an installed pattern's setup verb and returns its minted rows. */
export async function callRowVerb(
  identity: Identity,
  space: DID,
  id: string,
  verb: string,
  args: Record<string, unknown>,
): Promise<string[]> {
  const receipt = await run(
    identity,
    "call",
    `cf://${server.host}/${space}/${id}/${verb}`,
    JSON.stringify(args),
  );
  const minted: unknown = receipt.minted;
  if (
    !Array.isArray(minted) || !minted.every((row) => typeof row === "string")
  ) {
    throw new Error("Missing minted row addresses");
  }
  return minted;
}

/** Instantiates two boards from a single save in the same space. */
export async function installRowPair(
  identity: Identity,
  space: DID,
  entry: string,
) {
  const { base, id, lineage } = await installRoot(identity, space, entry);
  const { instance } = await run(identity, "instantiate", base, lineage);
  if (
    typeof instance !== "string" || !instance.startsWith(base + "/") ||
    instance === base + "/" + id
  ) {
    throw new Error("Expected a distinct second row instance");
  }
  return [id, instance.slice(base.length + 1)] as const;
}

/** Files discussion rows through the Topics UI's public verb. */
export async function fileRowTopics(
  identity: Identity,
  space: DID,
  board: string,
  titles: readonly string[],
  author: string,
) {
  // The nested record in `cf describe` names its fields by ordinal.
  const rows = titles.map((title) => ({ 0: author, 1: "", 2: [], 3: title }));
  const addresses = await callRowVerb(identity, space, board, "file", { rows });
  if (addresses.length !== titles.length) {
    throw new Error("Expected a minted address for each filed topic");
  }
  return addresses.map((address) => {
    const parsed = parseAddressStrict(address);
    if (parsed.space !== space || parsed.entity?.kind !== "row") {
      throw new Error("Expected a topic in the board's space");
    }
    return "cfrow1:" + parsed.entity.id.toHex();
  });
}

/**
 * Seeds a board and reads each child independently. These fixtures require
 * addressable topics and the stored activity order, even on a fresh board.
 */
export async function seedRowTopicChildren(
  page: Page,
  identity: Identity,
  spaceDid: DID,
  titles: string[],
  author: string,
) {
  const boardId = await installRowPattern(
    identity,
    spaceDid,
    "apps/topics/ui.tsx",
  );
  await gotoRow(page, { spaceDid, pieceId: boardId }, identity);
  const ids = await fileRowTopics(identity, spaceDid, boardId, titles, author);
  const topics = [];
  for (const [index, fid] of ids.entries()) {
    const child = `cf://${server.host}/${spaceDid}/${fid}`;
    const title = scalar(await run(identity, "read", child + "/title"));
    const lastActivityAt = scalar(
      await run(identity, "read", child + "/lastActivityAt"),
    );
    if (
      typeof title !== "string" || title !== titles[index] ||
      typeof lastActivityAt !== "number" || lastActivityAt <= 0
    ) {
      throw new Error("Missing topic title or activity in the seeded board");
    }
    topics.push({ fid, title, name: String(index + 1), lastActivityAt });
  }
  return { spaceDid, boardId, topics, seedDemand: "index" as const };
}

/** Extracts the only updated field from a scalar CLI view. */
function scalar(
  delivery: { edits: { op: string; fields?: Record<string, unknown> }[] },
) {
  const fields = delivery.edits.flatMap((edit) =>
    edit.op === "update" ? Object.values(edit.fields ?? {}) : []
  );
  if (fields.length !== 1) throw new Error("Expected one scalar row update");
  return fields[0];
}

/** Subscribes independently of Chrome until the suite releases its server. */
async function followScalar(
  identity: Identity,
  address: string,
  observe: (value: unknown) => void,
) {
  if (!deployment) throw new Error("Missing row deployment");
  const child = new Deno.Command(join(target(), "debug/cf"), {
    args: await signedArgs(identity, ["follow", address]),
    clearEnv: true,
    stdout: "piped",
  }).spawn();
  const ready = Promise.withResolvers<void>();
  let pending = "";
  let closing = false;
  const drain = child.stdout.pipeThrough(new TextDecoderStream()).pipeTo(
    new WritableStream({
      write(chunk) {
        const lines = (pending + chunk).split("\n");
        pending = lines.pop()!;
        for (const line of lines) {
          const delivery = JSON.parse(line);
          // Rebinding an unchanged scalar advances the subscription without
          // delivering a replacement value.
          if (delivery.status === "delta" && delivery.edits.length === 0) {
            continue;
          }
          observe(scalar(delivery));
          ready.resolve();
        }
      },
      close() {
        if (!closing) throw new Error("Row subscription ended unexpectedly");
      },
    }),
  );
  drain.catch(ready.reject);
  deployment.defer(async () => {
    closing = true;
    try {
      child.kill("SIGTERM");
    } catch (error) {
      if (!(error instanceof Deno.errors.NotFound)) throw error;
    } finally {
      await Promise.all([child.status, drain]);
    }
  });
  await ready.promise;
}

/** Opens a browser fixture with a direct writer and an independent result sink. */
export async function openRowScalar(
  identity: Identity,
  entry: string,
  field: "value" | "content",
  observe: (value: unknown) => void,
) {
  const space = await createRowSpace(identity);
  const { base, id, instance, input } = await installRoot(
    identity,
    space,
    entry,
    field === "value" ? { field, value: 0 } : undefined,
  );
  const address = instance + "/" + field;
  await followScalar(identity, address, observe);
  function check(path: string[]) {
    if (path.length !== 1 || path[0] !== field) {
      throw new Error("Unexpected row result path");
    }
  }
  return {
    getSpace: () => space,
    id,
    result: {
      async get(path: string[]) {
        check(path);
        return scalar(await run(identity, "read", address));
      },
      async set(value: string | number, path: string[]) {
        check(path);
        if (input === undefined) {
          await callRowVerb(identity, space, id, "setContent", {
            content: value,
          });
        } else {
          await run(
            identity,
            "bind",
            base,
            instance,
            String(input),
            JSON.stringify(value),
          );
        }
      },
    },
  };
}

/** Navigates to an installed instance and links a device through the shell dialog. */
export async function gotoRow(page: Page, view: AppView, identity: Identity) {
  if (!ROW_ENGINE || !identity) {
    throw new Error("Row navigation requires a test identity");
  }
  const { key, did } = await user(identity.did());
  let address: string;
  if ("builtin" in view && view.builtin === "home") {
    // Visiting another space must preserve the fresh principal's lack of
    // a Home. Installing one changes resolution of optional Home wishes.
    if (!homes.has(did)) {
      homes.set(
        did,
        run(identity, "home", "setup", "patterns/system/home/main.tsx"),
      );
    }
    await homes.get(did);
    address = `cf://${server.host}/${did}/~root`;
  } else if (
    "spaceDid" in view &&
    Object.keys(view).every((k) => k === "spaceDid" || k === "pieceId")
  ) {
    address = `cf://${server.host}/${view.spaceDid}/${view.pieceId ?? "~root"}`;
  } else {
    throw new Error(`Unsupported row view: ${JSON.stringify(view)}`);
  }
  const path = rowPath(address, false, server.host);
  const url = new URL(path, server).href;
  const bindings = page.astralPage.unsafelyGetCelestialBindings();
  // Switching principals drops the prior device before the new document boots.
  const principal = () =>
    page.evaluate(async (origin: string) => {
      if (
        location.origin !== origin ||
        !(await indexedDB.databases()).some((db) => db.name === "cf.row")
      ) return null;
      return new Promise<string | null>((resolve, reject) => {
        const open = indexedDB.open("cf.row");
        open.onerror = () => reject(open.error);
        open.onsuccess = () => {
          const db = open.result;
          const store = db.transaction("records").objectStore("records");
          // A device with a seed, and one whose key the browser holds.
          const [seed, held] = ["cf.row.device.v1", "cf.row.device.v2"].map(
            (key) => store.get(key),
          );
          db.close();
          held.onerror = () => reject(held.error);
          held.onsuccess = () =>
            resolve(
              (seed.result?.held ? held : seed).result?.principal ?? null,
            );
        };
      });
    }, { args: [server.origin] });
  const linked = await principal();
  if (linked && linked !== did) {
    await bindings.Storage.clearDataForOrigin({
      origin: server.origin,
      storageTypes: "local_storage,indexeddb",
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
    () =>
      !!document.querySelector(
        "main > *, body > p, .row-shell > .row-messages p",
      ),
    { events: ["change", "load"] },
  );
  const state = await page.evaluate(() => ({
    path: location.pathname,
    text: document.querySelector("main")?.innerText.slice(0, 160),
    error: document.querySelector("body > p, .row-shell > .row-messages p")
      ?.textContent,
  }));
  if (
    await principal() !== did || state.path !== path || state.error ||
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
