/** Drives the compiled row shell and its Wasm core in a fresh Chrome profile. */

import { readBrowserDevice } from "./row-device.fixture.ts";
import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";
import { dirname, join } from "@std/path";

import { didFromDigest } from "@commonfabric/lib-shell/row";

import {
  type Control,
  decodeClientMessage,
  decodeControl,
  decodeServerMessage,
  encodeControl,
  encodeMessage,
  type EndSession,
  FrameReader,
  FrameWriter,
  spaceArguments,
  spaceVerbs,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  chrome,
  type Page,
  type WebSocketRoute,
} from "../../client/integration/browser.ts";
import {
  createSpace,
  instantiate,
} from "../../client/integration/directory.ts";
import { RowDriver } from "../../client/src/driver/mod.ts";
import {
  commitGesture,
  sentEvent,
} from "../../client/scripts/browser-transfers.ts";
import { spaceDatabase } from "../../client/scripts/space-path.ts";
import {
  decodeDelegation,
  didFromPublicKey,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import { decodeSigned } from "../../client/src/trusted/interaction.ts";
import { rowLocation } from "../src/row/mod.ts";
import {
  installBuild,
  invite,
  seedCounter,
  withDirectory,
} from "./row-shell-directory.ts";

// Playwright's stable Chrome channel on headless Linux images.
const unavailable = Deno.build.os === "linux" &&
  !existsSync("/opt/google/chrome/chrome");

describe("row-shell-browser", { ignore: unavailable }, () => {
  it("joins with a linked device and renders committed clicks across a Chrome reload", async () => {
    const owner = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const principal = new SigningKey(seed).did;
    await chrome(async (page) => {
      await withDirectory(
        owner,
        principal,
        async (deployment) => {
          const link = await invite(deployment, owner);
          const address = link.searchParams.get("address")!.replace(
            /~space$/,
            "~root",
          );
          const root = rowLocation(link, { address, embed: false });
          const { space, instance } = await seedCounter(
            deployment,
            owner,
            address,
          );
          const errors: string[] = [];
          page.on("pageerror", (e) => errors.push(e.message));
          page.on("console", (msg) => {
            if (msg.type() === "error") errors.push(msg.text());
          });
          const records: string[] = [];
          let prompts = 0;
          await page.exposeFunction("promptRoot", () => {
            if (++prompts !== 1) throw new Error("Unexpected second prompt");
            return seed.toHex();
          });
          await page.exposeFunction(
            "recordLink",
            (verb: string, statement: string) => {
              expect(verb).toBe("record-delegation");
              records.push(statement);
            },
          );
          page.on("websocket", (socket) => {
            socket.on("socketerror", (e) => errors.push(String(e)));
          });
          const shell = await page.goto(link.href);
          expect(shell?.status()).toBe(200);
          expect(shell?.headers()["content-security-policy"]).toContain(
            "script-src 'self' 'wasm-unsafe-eval';",
          );
          // The bundle awaits its hashing core first, so `load` can precede this.
          await page.locator("body[data-fragment-cleared]")
            .waitFor({ state: "attached" });
          expect(
            await page.evaluate(
              () => [
                document.body.dataset.fragmentCleared,
                location.hash,
                location.href,
              ],
            ),
          )
            .toEqual(["true", "", link.origin + "/join"]);
          expect(prompts).toBe(0);
          await page.getByRole("button", { name: "Join", exact: true }).click();
          await page.getByText(/^Joined$|^Invitation unavailable/).waitFor();
          expect(await page.locator("pre").textContent(), errors.join("\n"))
            .toBe("Joined");
          expect(records).toHaveLength(1);
          const delegation = decodeDelegation(
            Uint8Array.fromBase64(records[0]),
          );
          expect(delegation.kind).toBe("represents");
          expect(delegation.issuer).toBe(principal);
          expect(delegation.delegate).not.toBe(principal);
          const storage = () =>
            page.evaluate(async () => ({
              local: { ...localStorage },
              session: { ...sessionStorage },
              databases: await indexedDB.databases(),
            }));
          const saved = await storage();
          const device = await page.evaluate(readBrowserDevice);
          expect(didFromPublicKey(Uint8Array.fromHex(device.publicKey!)))
            .toBe(delegation.delegate);
          expect(Object.keys(saved.local)).toEqual([]);
          expect(saved.session).toEqual({});
          expect(saved.databases.map((d) => d.name)).toContain("cf.row");
          expect(device).toEqual({
            principal,
            version: 1,
            publicKey: device.publicKey,
            chain: records,
          });
          for (
            const secret of [seed.toHex(), seed.toBase64(), link.hash.slice(1)]
          ) {
            expect(JSON.stringify(saved)).not.toContain(secret);
          }
          seed.fill(0);

          const counter = (count: number) =>
            page.getByRole("button", { name: String(count), exact: true });
          return {
            space,
            visit: async () => {
              const firsts: {
                principal: string;
                space: string;
                instance: string;
                position: bigint;
              }[] = [];
              page.on("websocket", (socket) => {
                socket.on("framereceived", ({ payload }) => {
                  if (typeof payload === "string") return;
                  const msg = decodeServerMessage(new Uint8Array(payload));
                  if (msg.kind !== "first") return;
                  const ids = new FrameReader(msg.identifiers, "payload");
                  ids.identifier(); // Session ID changes across reload.
                  firsts.push({
                    principal: ids.text(),
                    space: ids.identifier(),
                    instance: ids.identifier(),
                    position: msg.positions.space,
                  });
                });
              });
              const [socket] = await Promise.all([
                page.waitForEvent("websocket"),
                page.goto(root.href),
              ]);
              await counter(1).waitFor();

              expect(firsts).toHaveLength(1);
              expect(firsts[0]).toMatchObject({ principal, space, instance });
              const tab = await page.evaluate(() => history.state.cfTab);
              expect(tab).toBeTruthy();
              for (const count of [1, 2, 3]) {
                await commitGesture(socket, () => counter(count).click());
                await counter(count + 1).waitFor();
              }
              await page.reload();
              await counter(4).waitFor();
              expect(firsts).toEqual([
                firsts[0],
                {
                  principal,
                  space,
                  instance,
                  position: firsts[0].position + 3n,
                },
              ]);
              expect(await page.evaluate(() => history.state.cfTab)).toBe(tab);
              expect(await storage()).toEqual(saved);
              expect(prompts).toBe(1);
              await page.close();
              expect(errors).toEqual([]);
            },
          };
        },
        installBuild("../shell/test/row-shell-page.ts"),
      );
    }, ["--disable-updater-scheduler"]);
  });
});

/** An owner whose page takes the seed from a file. */
function ownerWithSeed() {
  const seed = crypto.getRandomValues(new Uint8Array(32));
  return { seed, key: new SigningKey(seed) };
}

/**
 * Saves a pattern, makes an instance of it, and writes the owner's key to a
 * file in `dir`. Returns the instance's page.
 */
async function placeInstance(
  source: URL,
  { url, identity, space: installed }: Parameters<
    Parameters<typeof withDirectory>[2]
  >[0],
  dir: string,
  owner: ReturnType<typeof ownerWithSeed>,
  standalone = false,
  imports: readonly string[] = [],
) {
  const space = standalone
    ? (await createSpace(url, identity, owner.key)).space
    : installed;
  const file = join(dir, "owner.key");
  await Deno.writeFile(file, owner.seed, { mode: 0o600 });
  const driver = await RowDriver.connectDirectory(
    url,
    owner.key,
    identity,
    space,
  );
  try {
    const entry = "main.tsx";
    const { result, revision } = await driver.save(
      {
        entry,
        modules: new Map([
          [entry, await Deno.readFile(source)],
          ...await Promise.all(
            imports.map(async (name) =>
              [name, await Deno.readFile(new URL(name, source))] as const
            ),
          ),
        ]),
      },
      "init",
      undefined,
      {
        condition: { kind: "first" },
        clientEventId: crypto.getRandomValues(new Uint8Array(32)).toHex(),
      },
    );
    if (
      result.kind !== "accepted" || result.outcome.kind !== "committed" ||
      revision === undefined
    ) throw new Error("Save failed");
    const { lineage } = JSON.parse(new TextDecoder().decode(result.lock));
    const instance = await instantiate(driver, lineage, false);
    const base = new URL(url);
    const did = didFromDigest(Uint8Array.fromHex(space));
    const route = rowLocation(base, {
      address: `cf://${base.host}/${did}/cfrow1:${instance}`,
      embed: false,
    });
    /** Saves the entry module once more, as `edit` changes it. */
    const update = async (edit: (text: string) => string) => {
      const text = edit(await Deno.readTextFile(source));
      const later = await RowDriver.connectDirectory(
        url,
        owner.key,
        identity,
        space,
      );
      try {
        const saved = await later.save(
          {
            entry,
            modules: new Map([[entry, new TextEncoder().encode(text)]]),
            lock: result.lock,
          },
          "update",
          undefined,
          { condition: { kind: "expectedRevision", revision } },
        );
        expect(saved, Deno.inspect(saved, { depth: 6 })).toMatchObject({
          result: { kind: "accepted", outcome: { kind: "committed" } },
        });
      } finally {
        await later.close();
      }
    };
    return { route, file, space, instance, update };
  } finally {
    await driver.close();
  }
}

/** The argument tag of an instance in another space. */
const externalInstance = 29;

/** Calls a verb whose only argument is an instance in another space. */
async function nameInstance(
  driver: RowDriver,
  instance: string,
  name: string,
  other: { space: string; instance: string },
) {
  // The session can name an instance only after it has seen it.
  await driver.forSpace(other.space).describe(other.instance);
  const target = await driver.describe(instance);
  const verb = target.exports.find((e) => e.name === name);
  if (verb?.kind !== "verb" || verb.event.kind !== "record") {
    throw new Error("Missing verb");
  }
  const argument = new FrameWriter("payload");
  argument.u32(1);
  argument.u32(verb.event.fields[0].id);
  argument.u8(externalInstance);
  argument.bytes(Uint8Array.fromHex(other.space));
  argument.bytes(Uint8Array.fromHex(other.instance));
  const options = { instance, planHash: target.planHash };
  const reply = await driver.call(verb.id, argument.finish(), options);
  expect(reply.kind).toBe("committed");
}

/** Lets everybody read a space of the driver's person. */
async function openSpace(driver: RowDriver, space: string) {
  const outcome = await driver.forSpace(space).invokeReviewed({
    space,
    handler: spaceVerbs.grant,
    arguments: spaceArguments(
      new Map([
        [1, { kind: "bytes", value: new Uint8Array() }],
        [2, { kind: "enum", value: 1 }],
      ]),
    ),
    createdAtMs: Date.now(),
    dispose() {},
  });
  expect(outcome.kind).toBe("committed");
}

/** Counts the parts that a frame names by their place in the one before it. */
function reusedParts({ identifiers }: { identifiers: Uint8Array }) {
  const { buffer, byteOffset, byteLength } = identifiers;
  const view = new DataView(buffer, byteOffset, byteLength);
  let marks = 0;
  for (let at = 0; at + 8 <= byteLength; at++) {
    if (
      view.getUint32(at, true) !== 0xffffffff ||
      view.getUint32(at + 4, true) > 100
    ) continue;
    marks++;
    at += 7;
  }
  // The list starts with the same mark, followed by its length.
  return Math.max(0, marks - 1);
}

/**
 * Saves source with its imported siblings and opens a new instance in a fresh
 * space or beside the installed root. `update` saves a changed entry module.
 */
async function exerciseInstance(
  source: URL,
  visit: (
    page: Page,
    key: string,
    update: (edit: (text: string) => string) => Promise<void>,
  ) => Promise<void>,
  standalone = false,
  imports: readonly string[] = [],
) {
  const owner = ownerWithSeed();
  await withDirectory(
    owner.key,
    owner.key.did,
    async (deployment, _, assets) => {
      const { route, file, update } = await placeInstance(
        source,
        deployment,
        dirname(assets),
        owner,
        standalone,
        imports,
      );
      await chrome(async (page) => {
        const closed: number[] = [];
        let admitted = false;
        page.on("websocket", (socket) => {
          socket.on("framereceived", ({ payload }) => {
            if (typeof payload === "string") return;
            const message = decodeServerMessage(new Uint8Array(payload));
            if (message.kind !== "editors") return;
            for (const { update, editors } of message.updates) {
              if (update.kind === "presence" && update.admitted) {
                admitted = true;
              }
              if (update.kind === "editorClosed") {
                for (const { subId } of editors) closed.push(subId);
              }
            }
          });
        });
        await page.goto(route.href);
        await page.getByLabel("Identity key file").setInputFiles(file);
        await visit(page, file, update);
        expect(closed).toEqual([]);
        if (await page.locator("cf-code-editor").count()) {
          expect(admitted).toBe(true);
        }
      });
    },
    installBuild("../shell/src/row/start.ts"),
    false,
    {},
    "commonfabric-row-server",
    // The shell also creates the owner's personal space at sign-in.
    standalone ? 3 : 2,
  );
}

/** Reads the subscription to a view that a page sends in `payload`. */
function viewRequest(payload: string | Uint8Array) {
  if (typeof payload === "string") return;
  const bytes = new Uint8Array(payload);
  // Handshakes and signed messages have formats of their own.
  if (bytes[5] >= 13 && bytes[5] <= 19 || bytes[5] === 41) return;
  const message = decodeClientMessage(bytes);
  return message.kind === "subscribe" ? message : undefined;
}

/** Makes the browser refuse to store unconfirmed actions from the next load. */
function failStorage(page: Page) {
  return page.addInitScript(() => {
    const { put } = IDBObjectStore.prototype;
    IDBObjectStore.prototype.put = function (value, key) {
      if (String(key).startsWith("cf.pending.")) {
        throw new DOMException("Full", "QuotaExceededError");
      }
      return put.call(this, value, key);
    };
  });
}

/**
 * Dismisses each question of the browser on the page, and records it. `close`
 * tries to close the page and returns once the browser has asked.
 */
function browserQuestions(page: Page) {
  const asked: string[] = [];
  page.on("dialog", (dialog) => {
    asked.push(dialog.type());
    dialog.dismiss().catch(() => {});
  });
  return {
    asked,
    async close() {
      const question = page.waitForEvent("dialog");
      await page.close({ runBeforeUnload: true });
      await question;
    },
  };
}

/**
 * Prepares the page's next load, so that a test can lose an action. The
 * returned function acts, keeps the first event of the page's instance from
 * the server, and returns how to end the session. `cut` closes the connection
 * without a message and leaves the next ones without an answer. It returns how
 * to end the session on them.
 */
async function loseAction(page: Page) {
  const instance = page.url().split("cfrow1:")[1].split("#")[0];
  const socket = new URL("/ws", page.url());
  socket.protocol = "ws:";
  type End = (message: Control) => void;
  let withheld: PromiseWithResolvers<{ end: End; cut(): Promise<End> }>;
  let withholding = false;
  let unanswered: PromiseWithResolvers<End> | undefined;
  const silent: WebSocketRoute[] = [];
  await page.routeWebSocket(socket.href, (route) => {
    if (unanswered) {
      silent.push(route);
      unanswered.resolve((message) => {
        unanswered = undefined;
        for (const route of silent) {
          route.send(Buffer.from(encodeControl(message)));
          route.close();
        }
      });
      return;
    }
    const server = route.connectToServer();
    const close = () => {
      route.close();
      server.close();
    };
    route.onMessage((message) => {
      if (!withholding || sentEvent(message)?.instance !== instance) {
        server.send(message);
        return;
      }
      withholding = false;
      withheld.resolve({
        end(message) {
          route.send(Buffer.from(encodeControl(message)));
          close();
        },
        cut() {
          unanswered = Promise.withResolvers();
          close();
          return unanswered.promise;
        },
      });
    });
    server.onMessage((message) => route.send(message));
  });
  return async (act: () => Promise<void>) => {
    withheld = Promise.withResolvers();
    withholding = true;
    await act();
    return await withheld.promise;
  };
}

/** Waits until the server has answered every action made on the page. */
function settled(page: Page) {
  return page.evaluate(() =>
    (globalThis as typeof globalThis & {
      commonfabric: { viewSettled(): Promise<void> };
    }).commonfabric.viewSettled()
  );
}

/** Where a test ends or stalls a connection, and the message that ends it. */
type Cut =
  /** The transport closes before the server has answered the device. */
  | { before: "welcome"; message?: Extract<EndSession, { kind: "refused" }> }
  /**
   * The server ends the session that it has just opened. Without a message it
   * keeps the connection and sends nothing more.
   */
  | { after: "welcome"; message?: Extract<EndSession, { kind: "closing" }> };

/** Removes the server's drawing of the first screen from a message. */
function withoutDrawing(bytes: string | Buffer) {
  if (typeof bytes === "string") return bytes;
  const message = decodeServerMessage(new Uint8Array(bytes));
  return message.kind === "first" && message.changes
    ? Buffer.from(encodeMessage({ ...message, changes: undefined }))
    : bytes;
}

/**
 * Ends the page's connections one after the other as `cuts` says, and passes
 * the later ones to the server. `edit` can change what the server sends. The
 * lists that this returns get the time at which each connection opened, its
 * socket, and the identifier and the target instance of each action that the
 * page sent on any of them.
 */
async function cutConnections(
  page: Page,
  cuts: Iterable<Cut> = [],
  edit = (bytes: string | Buffer) => bytes,
) {
  const next = cuts[Symbol.iterator]();
  const opened: number[] = [];
  const sockets: WebSocketRoute[] = [];
  const actions: { id: string; instance: string }[] = [];
  await page.routeWebSocket(/\/ws$/, (socket) => {
    opened.push(performance.now());
    sockets.push(socket);
    const { value: cut } = next.next();
    const server = socket.connectToServer();
    let ended = false;
    socket.onMessage((bytes) => {
      if (ended) return;
      if (typeof bytes !== "string" && bytes[5] === 41) {
        const event = decodeSigned(new Uint8Array(bytes));
        if (event.kind === "event") {
          actions.push({
            id: event.clientEventId.toHex(),
            instance: event.target.instance.toHex(),
          });
        }
      }
      server.send(bytes);
    });
    server.onMessage((bytes) => {
      if (ended) return;
      const reply = !cut || typeof bytes === "string"
        ? undefined
        : decodeControl(new Uint8Array(bytes));
      if (!cut || reply?.kind !== "welcome") {
        return socket.send(edit(bytes));
      }
      ended = true;
      if ("after" in cut) socket.send(bytes);
      if (cut.message) socket.send(Buffer.from(encodeControl(cut.message)));
      if (cut.message || "before" in cut) socket.close();
    });
  });
  return { opened, sockets, actions };
}

/**
 * Records what the page shows from its next navigation on: `shell` for the
 * shell's own page, `interrupted` for the notice of a lost connection, and
 * both where a person can see both. `loading` stands for the loading line, and
 * is recorded only beside that notice. The returned function reads the record.
 */
async function recordPage(page: Page) {
  await page.addInitScript(() => {
    const shown: string[] = [];
    Object.assign(globalThis, { shown });
    new MutationObserver(() => {
      const text = document.body?.innerText ?? "";
      const interrupted = text.includes("Connection interrupted.");
      const visible = [
        document.querySelector(".row-shell")?.checkVisibility() && "shell",
        interrupted && "interrupted",
        interrupted && text.includes("Loading…") && "loading",
      ].filter(Boolean).join(" ");
      if (visible && visible !== shown.at(-1)) shown.push(visible);
    }).observe(document, { childList: true, subtree: true });
  });
  return () =>
    page.evaluate(() => Reflect.get(globalThis, "shown") as string[]);
}

/** The time between each connection and the one before it, in milliseconds. */
function gaps(opened: number[]) {
  return opened.slice(1).map((time, i) => time - opened[i]);
}

describe("a page without its first content", { ignore: unavailable }, () => {
  const draft = new URL("./optional-draft.fixture.tsx", import.meta.url);

  it("opens by itself after `restart` and `expired`, once the time that the server names has passed", async () => {
    await exerciseInstance(draft, async (page) => {
      const input = page.locator("cf-input input");
      await input.waitFor();
      const shown = await recordPage(page);
      for (const reason of ["restart", "expired"] as const) {
        const { opened } = await cutConnections(page, [{
          after: "welcome",
          message: { kind: "closing", reason, retryAfterMs: 700 },
        }]);
        await page.reload();
        await input.waitFor();
        expect(gaps(opened)).toHaveLength(1);
        expect(gaps(opened)[0]).toBeGreaterThanOrEqual(700);
        expect(await shown()).toEqual(["shell", "interrupted", "shell"]);
        expect(await page.getByText("Connection interrupted.").count())
          .toBe(0);
      }
      await input.pressSequentially("Milk");
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.locator('p:text-is("Milk")').waitFor();
    });
  });

  it("opens by itself when the server is back after several attempts", async () => {
    await exerciseInstance(draft, async (page) => {
      const input = page.locator("cf-input input");
      await input.waitFor();
      const shown = await recordPage(page);
      const { opened } = await cutConnections(page, [
        { before: "welcome" },
        {
          before: "welcome",
          message: { kind: "refused", reason: "unavailable", features: [] },
        },
        { before: "welcome" },
      ]);
      let discoveries = 0;
      await page.route("**/.well-known/cf-server", (route) => {
        // The page itself needs the first one.
        discoveries++;
        return discoveries === 2 || discoveries === 3
          ? route.fulfill({ status: 503 })
          : route.continue();
      });
      await page.reload();
      await input.waitFor();
      expect(opened).toHaveLength(4);
      expect(discoveries).toBe(6);
      expect(await shown()).toEqual(["interrupted", "shell"]);
    });
  });

  it("uses the worker that it started early, and no second one, after its first connection is cut", async () => {
    await exerciseInstance(draft, async (page) => {
      const input = page.locator("cf-input input");
      await input.waitFor();
      let workers = 0;
      page.on("worker", () => workers++);
      const { opened } = await cutConnections(page, [{ before: "welcome" }]);
      const back = Promise.withResolvers<void>();
      let discoveries = 0;
      await page.route("**/.well-known/cf-server", async (route) => {
        // The page itself needs the first one.
        if (++discoveries === 2) await back.promise;
        await route.continue();
      });
      await page.reload();
      await page.getByText("Connection interrupted.").waitFor();
      expect([opened.length, workers]).toEqual([1, 1]);
      back.resolve();
      await input.waitFor();
      expect([opened.length, workers]).toEqual([2, 1]);
      await input.pressSequentially("Milk");
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.locator('p:text-is("Milk")').waitFor();
    });
  });

  it("waits longer before each attempt while the server ends every session, and keeps saying so", async () => {
    await exerciseInstance(draft, async (page) => {
      const input = page.locator("cf-input input");
      await input.waitFor();
      const shown = await recordPage(page);
      const { opened } = await cutConnections(
        page,
        Array.from({ length: 5 }, () => ({
          after: "welcome" as const,
          message: {
            kind: "closing" as const,
            reason: "restart" as const,
            retryAfterMs: 1,
          },
        })),
      );
      await page.reload();
      await input.waitFor();
      const waits = gaps(opened);
      expect(waits).toHaveLength(5);
      [1, 250, 500, 1000, 2000].forEach((least, i) =>
        expect(waits[i]).toBeGreaterThanOrEqual(least)
      );
      expect(await shown()).toEqual(["shell", "interrupted", "shell"]);
    });
  });

  it("says only that the connection is interrupted on a page that said it is loading", async () => {
    await exerciseInstance(draft, async (page) => {
      const input = page.locator("cf-input input");
      const loading = page.locator('[role=status]:text-is("Loading…")');
      await input.waitFor();
      const shown = await recordPage(page);

      // The server stops answering before it has described the pattern.
      const silent = await cutConnections(page, [
        { after: "welcome" },
        { after: "welcome" },
      ]);
      await page.reload();
      await loading.waitFor();
      await silent.sockets[0].close();
      await page.getByText("Connection interrupted.").waitFor();
      await loading.waitFor({ state: "attached" });
      await silent.sockets[1].close();
      await input.waitFor();
      expect(await shown()).toEqual(["shell", "interrupted", "shell"]);

      // The rows are there without a drawing, and the page cannot draw them
      // yet.
      const { sockets } = await cutConnections(page, [], withoutDrawing);
      const core = Promise.withResolvers<void>();
      await page.route("**/*.wasm", async (route) => {
        await core.promise;
        await route.continue();
      });
      await page.reload();
      await loading.waitFor();
      await sockets[0].close();
      await page.getByText("Connection interrupted.").waitFor();
      core.resolve();
      await input.waitFor();
      await page.getByText("Connection interrupted.").waitFor({
        state: "detached",
      });
      expect((await shown()).filter((s) => s.includes("loading"))).toEqual([]);
    });
  });

  for (const first of ["connection", "worker"]) {
    it(`keeps the server's drawing when the connection is cut before the worker is ready, and the ${first} is there first`, async () => {
      await exerciseInstance(draft, async (page) => {
        const input = page.locator("cf-input input");
        const interruption = page.getByText("Connection interrupted.");
        await input.waitFor();
        const shown = await recordPage(page);
        let workers = 0;
        page.on("worker", () => workers++);
        let redrawn = 0;
        page.on("console", (message) => {
          if (message.text().includes("was drawn again")) redrawn++;
        });
        const core = Promise.withResolvers<void>();
        await page.route("**/*.wasm", async (route) => {
          await core.promise;
          await route.continue();
        });
        const back = Promise.withResolvers<void>();
        let discoveries = 0;
        await page.route("**/.well-known/cf-server", async (route) => {
          // The page itself needs the first one.
          if (++discoveries === 2) await back.promise;
          await route.continue();
        });
        const { opened, sockets } = await cutConnections(page);
        await page.reload();

        // Only the server can have drawn this, since the core has not loaded.
        await input.waitFor();
        await page.locator("section:has(cf-input) > span").evaluate((span) =>
          span.dataset.drawn = "once"
        );
        const kept = page.locator("span[data-drawn=once]");
        await sockets[0].close();
        await interruption.waitFor();
        expect(await input.isVisible()).toBe(true);
        expect([opened.length, workers]).toEqual([1, 1]);

        if (first === "connection") {
          back.resolve();
          await interruption.waitFor({ state: "detached" });
        }
        core.resolve();
        // The session has no draft yet, so only the server can apply this one.
        await input.pressSequentially("Milk");
        await page.waitForFunction(() =>
          performance.getEntriesByName("row-tick").length > 0
        );
        if (first === "worker") {
          expect(await input.inputValue()).toBe("Milk");
          expect(await interruption.count()).toBe(1);
          expect(await page.getByText("Reload to try again.").count()).toBe(0);
          back.resolve();
          await interruption.waitFor({ state: "detached" });
        }
        await kept.and(page.locator('span:text-is("Milk")')).waitFor();
        expect(await input.inputValue()).toBe("Milk");

        await page.getByRole("button", { name: "Save draft" }).click();
        await page.locator('p:text-is("Milk")').waitFor();
        expect(await kept.count()).toBe(1);
        expect([opened.length, workers, redrawn]).toEqual([2, 1, 0]);
        expect(await page.getByText("Reload to try again.").count()).toBe(0);
        expect(await shown()).toEqual(["shell", "shell interrupted", "shell"]);
      });
    });
  }

  for (const [name, next] of [["Send", ""], ["Post", ""], ["Post", "Bread"]]) {
    const press = name === "Post" ? "a reviewed press" : "a press";
    const rest = next ? "keeps the next one" : "leaves the field empty";
    it(`shows the text of ${press} before the worker is ready, stores it once and ${rest}`, async () => {
      const source = new URL("./waiting-text.fixture.tsx", import.meta.url);
      await exerciseInstance(source, async (page) => {
        const input = page.locator("cf-input input");
        const send = page.getByRole("button", { name });
        const waiting = page.locator('span[aria-busy=true]:text-is("Milk")');
        const stored = page.locator("main p");
        await input.waitFor();
        const core = Promise.withResolvers<void>();
        await page.route("**/*.wasm", async (route) => {
          await core.promise;
          await route.continue();
        });
        const answers = Promise.withResolvers<void>();
        await page.routeWebSocket(/\/ws$/, (socket) => {
          const server = socket.connectToServer();
          socket.onMessage(async (bytes) => {
            // The server gets the letters and the press later.
            if (typeof bytes !== "string" && bytes[5] === 41) {
              await answers.promise;
            }
            server.send(bytes);
          });
        });
        await page.reload();

        // Only the server can have drawn this, since the core has not loaded.
        await input.waitFor();
        await input.fill("Milk");
        await send.click();
        if (next) await input.fill(next);
        await send.and(page.locator("[aria-busy=true]")).waitFor();
        expect(await waiting.count()).toBe(0);
        core.resolve();
        await waiting.waitFor();
        await send.and(page.locator(":not([aria-busy])")).waitFor();
        expect(await stored.count()).toBe(0);

        answers.resolve();
        await waiting.waitFor({ state: "detached" });
        await stored.waitFor();
        expect(await stored.allInnerTexts()).toEqual(["Milk"]);
        // The core empties the field at the latest with the server's answer.
        await page.waitForFunction(
          ({ field, next }) => (field as HTMLInputElement).value === next,
          { field: await input.elementHandle(), next },
        );
        await page.reload();
        await stored.waitFor();
        expect(await stored.allInnerTexts()).toEqual(["Milk"]);
      });
    });
  }

  it("asks for the key again when the first sign-in on a device is cut", async () => {
    await exerciseInstance(draft, async (page, key) => {
      const context = await page.context().browser()!.newContext();
      const guest = await context.newPage();
      const { opened } = await cutConnections(guest, [{ before: "welcome" }]);
      await guest.goto(page.url());
      const file = guest.getByLabel("Identity key file");
      await file.setInputFiles(key);
      await file.waitFor({ state: "detached" });
      await file.setInputFiles(key);
      await guest.locator("cf-input input").waitFor();
      expect(await guest.getByText("Connection interrupted.").count()).toBe(0);
      expect(opened.length).toBeGreaterThan(1);
      await context.close();
    });
  });

  it("ends on `authority`, and waits for the person", async () => {
    await exerciseInstance(draft, async (page) => {
      await page.locator("cf-input input").waitFor();
      const { opened } = await cutConnections(page, [{
        after: "welcome",
        message: { kind: "closing", reason: "authority" },
      }]);
      await page.reload();
      await page.getByText("Session ended (authority).").waitFor();
      expect(opened).toHaveLength(1);
      await page.getByRole("button", { name: "Reconnect" }).click();
      await page.locator("cf-input input").waitFor();
    });
  });

  it("stops when the page goes away between two attempts", async () => {
    await exerciseInstance(draft, async (page) => {
      await page.locator("cf-input input").waitFor();
      const { opened } = await cutConnections(page, [{
        after: "welcome",
        message: { kind: "closing", reason: "restart", retryAfterMs: 60_000 },
      }]);
      let discoveries = 0;
      await page.route("**/.well-known/cf-server", (route) => {
        discoveries++;
        return route.continue();
      });
      await page.clock.install();
      await page.reload();
      await page.getByText("Connection interrupted.").waitFor();
      await page.evaluate(() => dispatchEvent(new Event("pagehide")));
      await page.clock.runFor(120_000);
      expect([opened.length, discoveries]).toEqual([1, 1]);
    });
  });

  it("sends an action of the earlier visit once after a restart", async () => {
    await exerciseInstance(
      new URL("./session-list.fixture.tsx", import.meta.url),
      async (page) => {
        const input = page.locator("cf-input input");
        await input.waitFor();
        const earlier = await cutConnections(page);
        await page.reload();
        await input.pressSequentially("Milk");
        await page.locator('span:text-is("Milk")').waitFor();

        // The action waits for a connection. A new build then replaces the
        // page, which saves the action for the next visit.
        const back = Promise.withResolvers<void>();
        await page.route("**/.well-known/cf-server", async (route) => {
          await back.promise;
          await route.continue();
        });
        const later = await cutConnections(page, [
          {
            before: "welcome",
            message: {
              kind: "refused",
              reason: "update-required",
              features: [],
            },
          },
          {
            after: "welcome",
            message: { kind: "closing", reason: "restart", retryAfterMs: 1 },
          },
        ]);
        await Promise.all(earlier.sockets.map((socket) => socket.close()));
        await page.getByText("Connection interrupted.").waitFor();
        await page.getByRole("button", { name: "Add item" }).click();
        const reloaded = page.waitForEvent("load");
        back.resolve();
        await reloaded;
        const item = page.locator('p:text-is("Milk")');
        await item.waitFor();
        expect(await item.count()).toBe(1);
        expect(later.opened).toHaveLength(3);
        // The letters go out again too if their answers had not arrived. Only
        // the press is new, and nothing goes out twice.
        const instance = new URL(page.url()).pathname.split("cfrow1:")[1];
        const sent = (actions: typeof later.actions) =>
          actions.filter((action) => action.instance === instance)
            .map((action) => action.id);
        const ids = sent(later.actions);
        expect(new Set(ids).size).toBe(ids.length);
        expect(new Set(ids).difference(new Set(sent(earlier.actions))).size)
          .toBe(1);
      },
    );
  });
});

describe("directory instances", { ignore: unavailable }, () => {
  for (const standalone of [true, false]) {
    const location = standalone
      ? "a fresh space"
      : "a space with an installed root";
    it(`persists edits to a note instantiated in ${location}`, async () => {
      await exerciseInstance(
        new URL("../../../patterns/system/notes/note.tsx", import.meta.url),
        async (page) => {
          const editor = page.locator(
            "cf-code-editor[data-version] textarea:not([readonly])",
          );
          await editor.waitFor();
          const peer = await page.context().newPage();
          await peer.goto(page.url());
          await peer.locator(
            'cf-code-editor[data-version="0"] textarea:not([readonly])',
          ).waitFor();
          await editor.pressSequentially("Milk");
          const confirmed = page.locator(
            'cf-code-editor[data-pending=false]:not([data-version="0"]) textarea',
          );
          await confirmed.waitFor();
          const version = await page.locator("cf-code-editor").getAttribute(
            "data-version",
          );
          const remote = peer.locator(
            `cf-code-editor[data-version="${version}"] textarea`,
          );
          await remote.waitFor();
          expect(await remote.inputValue()).toBe("Milk");
          await peer.close();
          await page.reload();
          await editor.waitFor();
          expect(await editor.inputValue()).toBe("Milk");
        },
        standalone,
      );
    });
  }
  it("forwards a child event with and without a note to the parent", async () => {
    await exerciseInstance(
      new URL("./child-verb.fixture.tsx", import.meta.url),
      async (page) => {
        await page.getByRole("button", { name: "Done" }).click();
        await page.locator('p:text-is("s2 done ok")').waitFor();
        await page.getByRole("button", { name: "Open" }).click();
        const message = page.locator('p:text-is("s1 open none")');
        await message.waitFor();
        await page.reload();
        await message.waitFor();
      },
    );
  });
  it("commits a present or absent optional session draft", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page) => {
        const save = page.getByRole("button", { name: "Save draft" });
        const draft = page.locator("cf-input input");
        await draft.pressSequentially("Milk");
        await page.locator('span:text-is("Milk")').waitFor();
        await save.click();
        const saved = page.locator('p:text-is("Milk")');
        await saved.waitFor();
        await page.reload();
        await saved.waitFor();
        expect(await draft.inputValue()).toBe("");
        await save.click();
        await page.locator('p:text-is("No draft")').waitFor();
      },
    );
  });
  it("keeps the tab's draft and the page when the connection drops", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page) => {
        const draft = page.locator("cf-input input");
        // The page has stored the identity once it shows the pattern.
        await draft.waitFor();
        const sockets: WebSocketRoute[] = [];
        let online = Promise.resolve();
        await page.routeWebSocket(/\/ws$/, async (route) => {
          await online;
          route.connectToServer();
          sockets.push(route);
        });
        await page.reload();
        await draft.pressSequentially("Milk");
        const shown = page.locator('span:text-is("Milk")');
        await shown.waitFor();
        await shown.evaluate((span) => span.dataset.drawn = "once");
        const kept = page.locator("span[data-drawn=once]");
        const save = page.getByRole("button", { name: "Save draft" });
        const interruption = page.getByText("Connection interrupted.");
        const drop = async () => {
          const before = sockets.length;
          await Promise.all(sockets.splice(0, before).map((s) => s.close()));
          return before;
        };

        // A press waits for the connection, and the server gets the draft.
        const back = Promise.withResolvers<void>();
        online = back.promise;
        expect(await drop()).toBe(1);
        await interruption.waitFor();
        expect(await kept.textContent()).toBe("Milk");
        expect(await draft.inputValue()).toBe("Milk");
        await save.click();
        back.resolve();
        await page.locator('p:text-is("Milk")').waitFor();
        await interruption.waitFor({ state: "detached" });
        await kept.and(page.locator('span:text-is("")')).waitFor({
          state: "attached",
        });

        // The same view follows the next connection too, and the panels
        // around it read from the new connection.
        await draft.pressSequentially("Bread");
        await page.locator('span:text-is("Bread")').waitFor();
        const again = Promise.withResolvers<void>();
        online = again.promise;
        expect(await drop()).toBe(1);
        await interruption.waitFor();
        again.resolve();
        await interruption.waitFor({ state: "detached" });
        await page.evaluate(() =>
          (globalThis as typeof globalThis & {
            commonfabric: { viewSettled(): Promise<void> };
          }).commonfabric.viewSettled()
        );
        expect(await kept.textContent()).toBe("Bread");
        expect(await draft.inputValue()).toBe("Bread");
        await save.click();
        await page.locator('p:text-is("Bread")').waitFor();
        await page.getByRole("link", { name: "History" }).click();
        await page.getByLabel("History position").waitFor();
        expect(await kept.count()).toBe(1);
        await page.reload();
        await page.locator('p:text-is("Bread")').waitFor();
      },
    );
  });
  it("keeps a change while its space cannot be opened, and asks before it is lost", async () => {
    const owner = ownerWithSeed();
    await chrome((page) =>
      withDirectory(
        owner.key,
        owner.key.did,
        async (deployment, _, assets) => {
          const dir = dirname(assets);
          const { route, file, space } = await placeInstance(
            new URL("./optional-draft.fixture.tsx", import.meta.url),
            deployment,
            dir,
            owner,
          );
          let questions = 0;
          page.on("dialog", async (dialog) => {
            expect(dialog.type()).toBe("beforeunload");
            questions++;
            await dialog.dismiss();
          });
          await page.goto(route.href);
          await page.getByLabel("Identity key file").setInputFiles(file);
          await page.locator("cf-input input").pressSequentially("Milk");
          await page.locator('span:text-is("Milk")').waitFor();

          const database = spaceDatabase(dir, space);
          return {
            space,
            async stopped() {
              await Deno.rename(database, database + ".aside");
              await Deno.mkdir(database);
            },
            async visit() {
              await page.getByRole("button", { name: "Save draft" }).click();
              const notice = page.getByText(
                /cannot be opened now\. .+ not saved yet\./,
              );
              // The page says so after ten seconds.
              await notice.waitFor({ timeout: 60_000 });
              const asked = page.waitForEvent("dialog");
              await page.close({ runBeforeUnload: true });
              await asked;
              await notice.waitFor();

              await Deno.remove(database);
              await Deno.rename(database + ".aside", database);
              // The server waits up to 30 seconds before it tries again.
              const saved = page.locator('p:text-is("Milk")');
              await saved.waitFor({ timeout: 60_000 });
              await notice.waitFor({ state: "detached" });
              await page.reload();
              await saved.waitFor();
              expect(questions).toBe(1);
            },
          };
        },
        installBuild("../shell/src/row/start.ts"),
        false,
        {},
        "commonfabric-row-server",
        2,
      )
    );
  });
  it("saves a change that needs nothing from one that waits (CLIENT-139)", async () => {
    const ada = ownerWithSeed();
    const ben = ownerWithSeed();
    await chrome((page) =>
      withDirectory(
        ada.key,
        ben.key.did,
        async (deployment, _, assets) => {
          const dir = dirname(assets);
          const { url, identity } = deployment;
          // Ada may change both spaces, and Ben only the first.
          const { space } = await createSpace(
            url,
            identity,
            ada.key,
            undefined,
            ben.key.did,
          );
          const source = new URL(
            "./waiting-changes.fixture.tsx",
            import.meta.url,
          );
          const place = (space: string) =>
            placeInstance(source, { ...deployment, space }, dir, ada);
          const elsewhere = await place(deployment.space);
          const { route, file, instance } = await place(space);
          const closed = spaceDatabase(dir, elsewhere.space);
          const driver = await RowDriver.connectDirectory(
            url,
            ada.key,
            identity,
            space,
          );
          try {
            await nameInstance(driver, instance, "connect", elsewhere);
            // The first space keeps values that its changes read there.
            await openSpace(driver, elsewhere.space);
          } finally {
            await driver.close();
          }
          const other = join(dir, "other.key");
          await Deno.writeFile(other, ben.seed, { mode: 0o600 });
          const context = await page.context().browser()!.newContext();
          const reader = await context.newPage();
          for (const [view, key] of [[page, file], [reader, other]] as const) {
            await view.goto(route.href);
            await view.getByLabel("Identity key file").setInputFiles(key);
            await view.getByText("People: 0").waitFor();
          }
          const press = (name: string) =>
            page.getByRole("button", { name, exact: true }).click();
          await press("Add");
          await reader.getByText("Tea is open").waitFor();

          return {
            space,
            async stopped() {
              await Deno.rename(closed, closed + ".aside");
              await Deno.mkdir(closed);
            },
            async visit() {
              for (const name of ["Join", "Sign", "Publish", "Tick"]) {
                await press(name);
              }
              await reader.getByText("Tea is done").waitFor({
                timeout: 90_000,
              });
              // What reads the other space waits, and so does what follows.
              const waiting =
                /waits for another space\. 3 changes are not saved/;
              await page.getByText(waiting).waitFor({ timeout: 60_000 });
              await reader.getByText("Published: nothing").waitFor();
              expect(await reader.getByText("People: 0").count()).toBe(1);

              await Deno.remove(closed);
              await Deno.rename(closed + ".aside", closed);
              // The server waits up to 30 seconds before it tries again.
              await reader.getByText("Published: Signed Plan").waitFor({
                timeout: 90_000,
              });
              await reader.getByText("People: 2").waitFor();
            },
          };
        },
        installBuild("../shell/src/row/start.ts"),
        false,
        {},
        "commonfabric-row-server",
        3,
      )
    );
  });
  it("shows what a fresh page shows while the server leaves out unchanged parts", async () => {
    await exerciseInstance(
      new URL("./reused-parts.fixture.tsx", import.meta.url),
      async (page, _key, update) => {
        await page.getByRole("button", { name: "Fill" }).waitFor();
        const errors: string[] = [];
        page.on("pageerror", (error) => errors.push(error.message));
        const sockets: WebSocketRoute[] = [];
        let online = Promise.resolve();
        let held: (() => void)[] | undefined;
        // The most parts that one frame since the last press left out.
        let reused = 0;
        await page.routeWebSocket(/\/ws$/, async (route) => {
          await online;
          const server = route.connectToServer();
          sockets.push(route);
          server.onMessage((data) => {
            if (typeof data !== "string") {
              const message = decodeServerMessage(new Uint8Array(data));
              // The page also gets frames that only answer its own requests.
              if (message.kind === "frame") {
                reused = Math.max(reused, reusedParts(message));
              }
            }
            const deliver = () => route.send(data);
            if (held) held.push(deliver);
            else deliver();
          });
        });
        await page.reload();
        const peer = await page.context().newPage();
        await peer.goto(page.url());

        let presses = 0;
        const shows = (at: Page) =>
          at.locator(`section > i:text-is("${presses} presses")`).waitFor();
        const press = async (from: Page, name: string, seen = [page, peer]) => {
          presses++;
          reused = 0;
          await from.getByRole("button", { name, exact: true }).click();
          await Promise.all(seen.map(shows));
        };
        const text = async (at: Page) => {
          await shows(at);
          await at.evaluate(() =>
            (globalThis as typeof globalThis & {
              commonfabric: { viewSettled(): Promise<void> };
            }).commonfabric.viewSettled()
          );
          return await at.locator("section:has(> i)").innerText();
        };
        const matchesFresh = async (...contents: string[]) => {
          const fresh = await page.context().newPage();
          await fresh.goto(page.url());
          await fresh.getByRole("button", { name: "Count Card 12" }).waitFor();
          const expected = await text(fresh);
          for (const content of contents) expect(expected).toContain(content);
          expect(await text(page)).toBe(expected);
          expect(await text(peer)).toBe(expected);
          await fresh.close();
        };

        await press(page, "Fill");
        await press(peer, "Count Card 3");
        await press(peer, "Count Card 3");
        // The other eleven parts are the same as in the frame before.
        expect(reused).toBe(11);
        await press(page, "Count Card 4");
        await matchesFresh("Card 3 has 2", "Card 4 has 1");

        // A part goes, another one changes, and the first one comes back.
        await press(peer, "Turn Card 5");
        await press(peer, "Count Card 6");
        await press(peer, "Turn Card 5");
        await matchesFresh("Card 5 has 0", "Card 6 has 1");

        await press(peer, "Reverse");
        await press(peer, "Count Card 3");
        await matchesFresh("Card 3 has 3");

        // Several frames wait on the way and arrive together.
        held = [];
        await press(peer, "Count Card 1", [peer]);
        await press(peer, "Turn Card 2", [peer]);
        await press(peer, "Count Card 3", [peer]);
        const waiting = held;
        held = undefined;
        for (const deliver of waiting) deliver();
        await matchesFresh("Card 1 has 1", "Closed", "Card 3 has 4");

        // The page misses changes while it has no connection.
        const back = Promise.withResolvers<void>();
        online = back.promise;
        await Promise.all(sockets.splice(0).map((socket) => socket.close()));
        await page.getByText("Connection interrupted.").waitFor();
        await press(peer, "Turn Card 2", [peer]);
        await press(peer, "Count Card 7", [peer]);
        back.resolve();
        await shows(page);
        await press(peer, "Count Card 8");
        await press(peer, "Count Card 8");
        expect(reused).toBe(11);
        await matchesFresh("Card 2 has 0", "Card 7 has 1", "Card 8 has 2");

        await update((source) => source.replace("} has {", "} holds {"));
        const changed = 'b:text-is("Card 8 holds 2")';
        await Promise.all(
          [page, peer].map((at) => at.locator(changed).waitFor()),
        );
        await press(peer, "Count Card 9");
        await press(page, "Reverse");
        await matchesFresh("Card 8 holds 2", "Card 9 holds 1");
        expect(errors).toEqual([]);
      },
    );
  });
  it("keeps every letter that a person types before the server answers", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page) => {
        const draft = page.locator("cf-input input");
        await draft.waitFor();
        // Each answer arrives several letters after the one it belongs to.
        await page.routeWebSocket(/./, (socket) => {
          const server = socket.connectToServer();
          server.onMessage((message) => {
            setTimeout(() => socket.send(message), 300);
          });
        });
        await page.reload();
        const text = "Milk and honey";
        await draft.pressSequentially(text, { delay: 60 });
        expect(await draft.inputValue()).toBe(text);
        await page.getByRole("button", { name: "Save draft" }).click();
        await page.locator(`p:text-is("${text}")`).waitFor();
        expect(await draft.inputValue()).toBe("");
      },
    );
  });
  it("keeps a separate session count for repeated static tabs", async () => {
    await exerciseInstance(
      new URL("./static-tabs.fixture.tsx", import.meta.url),
      async (page) => {
        const tabs = page.getByRole("button", { name: /^Steps [0-2]$/ });
        await tabs.nth(1).click();
        const changed = page.getByRole("button", {
          name: "Steps 1",
          exact: true,
        });
        await changed.waitFor();
        expect(await tabs.allTextContents()).toEqual(["Steps 0", "Steps 1"]);
        await changed.click();
        await page.getByRole("button", { name: "Steps 2", exact: true })
          .waitFor();
        expect(await tabs.allTextContents()).toEqual(["Steps 0", "Steps 2"]);
      },
    );
  });
  it("shows the default of a field that only a part declares", async () => {
    await exerciseInstance(
      new URL("./part-default.fixture.tsx", import.meta.url),
      async (page) => {
        await page.getByText("Oven counts 7", { exact: true }).waitFor();
        await page.getByText("Pan counts 3", { exact: true }).waitFor();
      },
    );
  });
  it("renders the local draft and commits it with Add item", async () => {
    await exerciseInstance(
      new URL("./session-list.fixture.tsx", import.meta.url),
      async (page) => {
        await page.locator("cf-input input").pressSequentially("Milk");
        await page.locator('span:text-is("Milk")').waitFor();
        await page.getByRole("button", { name: "Add item" }).click();
        const item = page.locator('p:text-is("Milk")');
        await item.waitFor();
        await page.locator('span:text-is("Milk")').waitFor({ state: "hidden" });
        expect(await page.locator("cf-input input").inputValue()).toBe("");
        await page.reload();
        await item.waitFor();
      },
    );
  });
  for (const received of [false, true]) {
    const lost = received ? "answer to an action" : "action";
    it(`keeps an unanswered action when the server ends the session, and commits it once after Reconnect, where the ${lost} is lost (T-CONN-10)`, async () => {
      await exerciseInstance(
        new URL("./session-list.fixture.tsx", import.meta.url),
        async (page) => {
          const input = page.locator("cf-input input");
          await input.waitFor();
          const questions = browserQuestions(page);
          let events: string[] = [];
          let withheld: PromiseWithResolvers<() => void> | undefined;
          let blocked = false;
          const instance = page.url().split("cfrow1:")[1];
          const socket = new URL("/ws", page.url());
          socket.protocol = "ws:";
          await page.routeWebSocket(socket.href, (route) => {
            const server = route.connectToServer();
            const end = (message: Control = {
              kind: "closing",
              reason: "authority",
            }) => {
              route.send(Buffer.from(encodeControl(message)));
              route.close();
              server.close();
            };
            let sent: string | undefined;
            route.onMessage((message) => {
              if (blocked) {
                end({
                  kind: "refused",
                  reason: "authentication",
                  features: [],
                });
                return;
              }
              // The page also sends events to the person's home space.
              const event = sentEvent(message);
              const id = event?.instance === instance ? event?.id : undefined;
              if (id) events.push(id);
              if (withheld && id) {
                sent = id;
                if (!received) {
                  withheld.resolve(end);
                  return;
                }
              }
              server.send(message);
            });
            server.onMessage((message) => {
              if (withheld && sent && typeof message !== "string") {
                const answer = decodeServerMessage(new Uint8Array(message));
                if (
                  answer.kind === "frame" &&
                  answer.outcomes.some((o) => o.clientEventId === sent)
                ) withheld.resolve(end);
                return;
              }
              route.send(message);
            });
          });
          await page.reload();
          await input.pressSequentially("Milk");
          await page.locator('span:text-is("Milk")').waitFor();

          await settled(page);
          events = [];
          withheld = Promise.withResolvers();
          await page.getByRole("button", { name: "Add item" }).click();
          const end = await withheld.promise;
          withheld = undefined;
          blocked = true;
          end();
          await page.getByText("Session ended (authority).").waitFor();
          // The kept action goes with the tab.
          await page.getByText("1 change is kept on this page").waitFor();
          await questions.close();
          // The server still refuses this client.
          await page.getByRole("button", { name: "Reconnect" }).click();
          await page.getByText("Session ended (authentication).").waitFor();
          blocked = false;
          await page.getByRole("button", { name: "Reconnect" }).click();
          const item = page.locator('p:text-is("Milk")');
          await item.waitFor();
          expect(await item.count()).toBe(1);
          // Reconnect keeps the action, so the browser asks nothing.
          expect(questions.asked).toEqual(["beforeunload"]);
          const [id] = events;
          expect(events).toEqual(received ? [id] : [id, id]);
          // The browser asks until the page has the outcome of the action.
          await settled(page);
          await page.reload();
          await item.waitFor();
          expect(await item.count()).toBe(1);
          expect(questions.asked).toEqual(["beforeunload"]);
        },
      );
    });
  }
  it("asks nothing when an update replaces the page with an unanswered action, and commits it once (T-CONN-10)", async () => {
    await exerciseInstance(
      new URL("./session-list.fixture.tsx", import.meta.url),
      async (page) => {
        const input = page.locator("cf-input input");
        await input.waitFor();
        const questions = browserQuestions(page);
        const lose = await loseAction(page);
        await page.reload();
        await input.pressSequentially("Milk");
        await page.locator('span:text-is("Milk")').waitFor();
        await settled(page);
        // The pattern does not use the fragment, so the page stays.
        await page.evaluate(() => {
          location.hash = "#topic=1";
        });
        const { end } = await lose(() =>
          page.getByRole("button", { name: "Add item" }).click()
        );
        end({ kind: "closing", reason: "features" });
        const item = page.locator('p:text-is("Milk")');
        await item.waitFor();
        await settled(page);
        expect(await item.count()).toBe(1);
        expect(questions.asked).toEqual([]);
      },
    );
  });
  it("asks before another fragment loads an interrupted page again, and commits the action that an ended page kept", async () => {
    await exerciseInstance(
      new URL("../../../patterns/apps/topics/ui.tsx", import.meta.url),
      async (page) => {
        const questions = browserQuestions(page);
        const lose = await loseAction(page);
        await page.getByText("New Topic", { exact: true }).waitFor();
        await page.reload();
        await page.getByText("New Topic", { exact: true }).click();
        await page.getByLabel("Title").locator("input").fill("Lunch");
        await page.getByLabel("Body").locator("input").fill("Text");
        await settled(page);
        const { cut } = await lose(() =>
          page.getByRole("button", { name: "File Topic", exact: true }).click()
        );
        const open = (topic: number) =>
          page.evaluate((hash) => {
            location.hash = hash;
          }, "#topic=" + topic);
        const end = await cut();
        const asked = page.waitForEvent("dialog");
        await open(2);
        await asked;
        end({ kind: "refused", reason: "authentication", features: [] });
        await page.getByText(/kept on this page/).waitFor();
        await open(1);
        const topic = page.getByRole("button", { name: "#1 Lunch · " });
        await topic.waitFor();
        expect(questions.asked).toEqual(["beforeunload"]);
        // Each entry of the page's history leads to the same stored actions.
        const tab = () => page.evaluate(() => history.state.cfTab);
        const kept = await tab();
        for (const fragment of ["#topic=2", ""]) {
          await settled(page);
          const loaded = page.waitForEvent("load");
          await page.goBack();
          await loaded;
          await topic.waitFor();
          expect(new URL(page.url()).hash).toBe(fragment);
          expect(await tab()).toBe(kept);
          expect(await topic.count()).toBe(1);
        }
      },
      false,
      ["audit.ts", "board.ts"],
    );
  });
  for (
    const [when, reason] of [
      ["after the session has ended", "authority"],
      ["before an update", "features"],
    ] as const
  ) {
    it(`commits an unanswered action once when the same address is opened again ${when}`, async () => {
      await exerciseInstance(
        new URL("./session-list.fixture.tsx", import.meta.url),
        async (page) => {
          const input = page.locator("cf-input input");
          await input.waitFor();
          const questions = browserQuestions(page);
          const lose = await loseAction(page);
          await page.reload();
          await input.waitFor();
          await page.evaluate(() => {
            location.hash = "#topic=1";
          });
          await input.pressSequentially("Milk");
          await page.locator('span:text-is("Milk")').waitFor();
          await settled(page);
          // The page stays, since it is at this address already.
          const openAgain = () => page.goto(page.url());
          if (reason === "features") await openAgain();
          const { end } = await lose(() =>
            page.getByRole("button", { name: "Add item" }).click()
          );
          end({ kind: "closing", reason });
          if (reason === "authority") {
            const kept = page.getByText("1 change is kept on this page");
            await kept.waitFor();
            await openAgain();
            expect(await kept.count()).toBe(1);
            await page.getByRole("button", { name: "Reconnect" }).click();
          }
          const item = page.locator('p:text-is("Milk")');
          await item.waitFor();
          await settled(page);
          expect(await item.count()).toBe(1);
          expect(questions.asked).toEqual([]);
        },
      );
    });
  }
  for (const hash of ["#topic=2", "#topic=1"]) {
    it(`commits a kept action once when ${hash} is opened while the page of #topic=1 starts`, async () => {
      await exerciseInstance(
        new URL("./session-list.fixture.tsx", import.meta.url),
        async (page) => {
          const input = page.locator("cf-input input");
          await input.waitFor();
          const questions = browserQuestions(page);
          const lose = await loseAction(page);
          await page.evaluate(() => {
            location.hash = "#topic=1";
          });
          await page.reload();
          await input.pressSequentially("Milk");
          await page.locator('span:text-is("Milk")').waitFor();
          await settled(page);
          const { end } = await lose(() =>
            page.getByRole("button", { name: "Add item" }).click()
          );
          end({ kind: "closing", reason: "authority" });
          await page.getByText("1 change is kept on this page").waitFor();

          // The next page waits for the server's description.
          const asked = Promise.withResolvers<void>();
          const answer = Promise.withResolvers<void>();
          await page.route("**/.well-known/cf-server*", async (route) => {
            asked.resolve();
            await answer.promise;
            await route.continue();
          });
          await page.getByRole("button", { name: "Reconnect" }).click();
          await asked.promise;
          await page.waitForLoadState("domcontentloaded");
          await page.goto(page.url().split("#")[0] + hash);
          answer.resolve();

          const item = page.locator('p:text-is("Milk")');
          await item.waitFor();
          await settled(page);
          expect(await item.count()).toBe(1);
          expect(questions.asked).toEqual([]);
        },
      );
    });
  }
  for (const reason of ["authority", "features"] as const) {
    for (const [typed, lost] of [[" ", ""], [" and bread", "and bread"]]) {
      const title = lost ? "shows the text" : "shows nothing new without text";
      it(`${title} that an editor has not sent when the session ends (${reason})`, async () => {
        await exerciseInstance(
          new URL("./shared-texts.fixture.tsx", import.meta.url),
          async (page) => {
            const editor = page.locator("cf-code-editor").first();
            const input = editor.locator("textarea:not([readonly])");
            await input.waitFor();
            const questions = browserQuestions(page);
            const lose = await loseAction(page);
            await page.reload();
            await input.pressSequentially("Soup");
            await page.locator(
              'cf-code-editor[data-pending=false]:not([data-version="0"])',
            ).first().waitFor();
            await settled(page);

            // The editor sends one edit at a time, so the first letter goes.
            const { end } = await lose(() => input.pressSequentially(typed));
            expect(await input.inputValue()).toBe("Soup" + typed);
            let loaded = page.waitForEvent("load");
            end({ kind: "closing", reason });
            const go = page.getByRole("button", {
              name: reason === "features"
                ? "Load the new version"
                : "Reconnect",
            });
            if (lost || reason === "authority") {
              await go.waitFor();
              const notice = page.getByRole("alert");
              expect(await notice.locator("p").allTextContents())
                .toEqual(lost ? [lost] : []);
              expect(await page.getByText("Not kept.").count())
                .toBe(lost ? 1 : 0);
              if (reason === "authority") {
                await page.getByText("1 change is kept on this page").waitFor();
              }
              loaded = page.waitForEvent("load");
              await go.click();
            }
            await loaded;
            // The next page has the edit that was sent, and no notice.
            await input.waitFor();
            await settled(page);
            expect(await input.inputValue()).toBe("Soup ");
            expect(await go.count()).toBe(0);
            expect(await page.getByText("Not kept.").count()).toBe(0);
            expect(questions.asked).toEqual([]);
          },
        );
      });
    }
  }
  it("commits a kept action once when the person goes back from the ended page to another fragment", async () => {
    await exerciseInstance(
      new URL("../../../patterns/apps/topics/ui.tsx", import.meta.url),
      async (page) => {
        const questions = browserQuestions(page);
        const lose = await loseAction(page);
        await page.getByText("New Topic", { exact: true }).waitFor();
        await page.reload();
        await page.getByText("New Topic", { exact: true }).click();
        await page.getByLabel("Title").locator("input").fill("Lunch");
        await page.getByLabel("Body").locator("input").fill("Text");
        await settled(page);
        const { cut } = await lose(() =>
          page.getByRole("button", { name: "File Topic", exact: true }).click()
        );
        const end = await cut();
        for (const fragment of ["#topic=1", "#topic=2"]) {
          const asked = page.waitForEvent("dialog");
          await page.evaluate((hash) => {
            location.hash = hash;
          }, fragment);
          await asked;
        }
        end({ kind: "refused", reason: "authentication", features: [] });
        await page.getByText("1 change is kept on this page").waitFor();
        await page.goBack();
        const topic = page.getByRole("button", { name: "#1 Lunch · " });
        await topic.waitFor();
        await settled(page);
        expect(new URL(page.url()).hash).toBe("#topic=1");
        expect(await topic.count()).toBe(1);
        await page.getByText("1 filed", { exact: true }).waitFor();
        expect(questions.asked).toEqual(["beforeunload", "beforeunload"]);
      },
      false,
      ["audit.ts", "board.ts"],
    );
  });
  it("sends an action once after two connections in a row are lost (T-CONN-10)", async () => {
    await exerciseInstance(
      new URL("./session-list.fixture.tsx", import.meta.url),
      async (page) => {
        const input = page.locator("cf-input input");
        await input.waitFor();
        const add = page.getByRole("button", { name: "Add item" });
        const instance = page.url().split("cfrow1:")[1];
        const socket = new URL("/ws", page.url());
        socket.protocol = "ws:";
        const events: string[] = [];
        let losing = false;
        let lost = 0;
        await page.routeWebSocket(socket.href, (route) => {
          const server = route.connectToServer();
          let open = true;
          const lose = () => {
            open = false;
            lost++;
            route.close();
            server.close();
          };
          route.onMessage((message) => {
            if (!open) return;
            const event = sentEvent(message);
            if (event?.instance === instance) events.push(event.id);
            // The first connection is lost with the action, and the second
            // one at its first message after the handshake.
            const kind = Number(message[5]);
            const opened = kind < 13 || kind > 19;
            if (losing && (event?.instance === instance || lost && opened)) {
              if (lost) losing = false;
              lose();
              return;
            }
            server.send(message);
          });
          server.onMessage((message) => {
            if (open) route.send(message);
          });
        });
        await page.reload();
        await input.pressSequentially("Milk");
        await page.locator('span:text-is("Milk")').waitFor();
        await settled(page);
        events.length = 0;
        losing = true;
        await add.click();
        const milk = page.locator('p:text-is("Milk")');
        await milk.waitFor();
        expect(lost).toBe(2);
        expect(new Set(events).size).toBe(1);
        // The page that is drawn again accepts the next action.
        await input.pressSequentially("Eggs");
        await page.locator('span:text-is("Eggs")').waitFor();
        await add.click();
        await page.locator('p:text-is("Eggs")').waitFor();
        expect(await milk.count()).toBe(1);
      },
    );
  });
  it("shows no error of a recovery that a newer one replaced (T-CONN-10)", async () => {
    await exerciseInstance(
      new URL("./session-list.fixture.tsx", import.meta.url),
      async (page) => {
        const input = page.locator("cf-input input");
        await input.waitFor();
        const instance = page.url().split("cfrow1:")[1];
        const socket = new URL("/ws", page.url());
        socket.protocol = "ws:";
        let state: "open" | "losing" | "lost" | "refused" = "open";
        let lost = 0;
        await page.routeWebSocket(socket.href, (route) => {
          const server = route.connectToServer();
          const drawing = state === "refused";
          let open = true;
          const lose = () => {
            open = false;
            lost++;
            route.close();
            server.close();
          };
          route.onMessage((message) => {
            if (!open) return;
            if (
              state === "losing" && sentEvent(message)?.instance === instance
            ) {
              state = "lost";
              return lose();
            }
            // The page draws itself again when the server refuses the view
            // that it moves to the new connection.
            const request = state === "lost" && viewRequest(message);
            if (request && request.instance === instance) {
              state = "refused";
              route.send(Buffer.from(encodeMessage({
                kind: "refusal",
                seq: 1n,
                subId: request.subId,
                requestId: request.requestId,
                reason: "refused",
              })));
              return;
            }
            // The connection that draws it is lost at its first message
            // after the handshake.
            const kind = Number(message[5]);
            if (drawing && state === "refused" && (kind < 13 || kind > 19)) {
              state = "open";
              return lose();
            }
            server.send(message);
          });
          server.onMessage((message) => {
            if (open) route.send(message);
          });
        });
        await page.reload();
        await input.pressSequentially("Milk");
        await page.locator('span:text-is("Milk")').waitFor();
        await settled(page);
        state = "losing";
        await page.getByRole("button", { name: "Add item" }).click();
        const milk = page.locator('p:text-is("Milk")');
        await milk.waitFor();
        await settled(page);
        expect(lost).toBe(2);
        expect(await milk.count()).toBe(1);
        // Everything that the page shows is in the frame that it drew last.
        expect(await page.locator("body > p").allTextContents()).toEqual([]);
      },
    );
  });
  for (const stored of [true, false]) {
    it(`stays ended when its connection closes after the page could not be drawn again, and ${stored ? "keeps" : "names"} the unanswered action (T-CONN-10)`, async () => {
      await exerciseInstance(
        new URL("./session-list.fixture.tsx", import.meta.url),
        async (page) => {
          const input = page.locator("cf-input input");
          await input.waitFor();
          const questions = browserQuestions(page);
          const instance = page.url().split("cfrow1:")[1];
          const socket = new URL("/ws", page.url());
          socket.protocol = "ws:";
          const withheld = Promise.withResolvers<() => void>();
          const closing = Promise.withResolvers<() => void>();
          let state: "open" | "withholding" | "lost" | "refused" = "open";
          await page.routeWebSocket(socket.href, (route) => {
            const server = route.connectToServer();
            const close = () => {
              route.close();
              server.close();
            };
            if (state === "refused") {
              route.onClose(() => closing.resolve(close));
            }
            route.onMessage((message) => {
              if (
                state === "withholding" &&
                sentEvent(message)?.instance === instance
              ) {
                state = "lost";
                withheld.resolve(close);
                return;
              }
              // The page draws itself again when the server refuses the view
              // that it moves to the new connection.
              const request = state === "lost" && viewRequest(message);
              if (request && request.instance === instance) {
                state = "refused";
                route.send(Buffer.from(encodeMessage({
                  kind: "refusal",
                  seq: 1n,
                  subId: request.subId,
                  requestId: request.requestId,
                  reason: "refused",
                })));
              } else server.send(message);
            });
            server.onMessage((message) => route.send(message));
          });
          if (!stored) await failStorage(page);
          await page.reload();
          await input.pressSequentially("Milk");
          await page.locator('span:text-is("Milk")').waitFor();
          await settled(page);
          state = "withholding";
          await page.getByRole("button", { name: "Add item" }).click();
          const lose = await withheld.promise;
          // The page cannot be drawn again on an open connection.
          await page.evaluate(() => {
            globalThis.IntersectionObserver = class {
              constructor() {
                throw new Error("Not drawn");
              }
            } as unknown as typeof IntersectionObserver;
          });
          lose();
          if (!stored) {
            const dialog = page.getByRole("dialog");
            await dialog.getByText("could not be saved").waitFor();
            const actions = dialog.getByRole("listitem");
            expect(await actions.count()).toBe(1);
            expect(await actions.textContent()).toContain(instance);
            await questions.close();
            await dialog.getByRole("button", {
              name: "Continue without saving",
            })
              .click();
          }
          const why = page.getByText("Could not reconnect: Not drawn");
          await why.waitFor();
          const close = await closing.promise;
          state = "open";
          close();
          await page.evaluate(() => new Promise(requestAnimationFrame));
          expect(await page.getByText("Connection interrupted").count()).toBe(
            0,
          );
          expect(await why.count()).toBe(1);
          expect(await page.getByText("1 change is kept on this page").count())
            .toBe(stored ? 1 : 0);
          await page.getByRole("button", { name: "Reconnect" }).click();
          const milk = page.locator('p:text-is("Milk")');
          await input.waitFor();
          if (stored) await milk.waitFor();
          expect(await milk.count()).toBe(stored ? 1 : 0);
          expect(questions.asked).toEqual(stored ? [] : ["beforeunload"]);
        },
      );
    });
  }
  for (
    const cause of ["a build that cannot be verified", "a failed reconnect"]
  ) {
    for (const stored of [true, false]) {
      it(`${stored ? "keeps" : "names"} an unanswered action after ${cause}, and offers Reconnect (T-CONN-10)`, async () => {
        await exerciseInstance(
          new URL("./session-list.fixture.tsx", import.meta.url),
          async (page) => {
            const input = page.locator("cf-input input");
            await input.waitFor();
            const instance = page.url().split("cfrow1:")[1];
            const socket = new URL("/ws", page.url());
            socket.protocol = "ws:";
            let withheld: PromiseWithResolvers<() => void> | undefined;
            await page.routeWebSocket(socket.href, (route) => {
              const server = route.connectToServer();
              route.onMessage((message) => {
                if (!withheld || sentEvent(message)?.instance !== instance) {
                  server.send(message);
                  return;
                }
                withheld.resolve(() => {
                  if (cause !== "a failed reconnect") {
                    route.send(Buffer.from(
                      encodeControl({ kind: "closing", reason: "features" }),
                    ));
                  }
                  route.close();
                  server.close();
                });
              });
              server.onMessage((message) => route.send(message));
            });
            if (!stored) {
              await failStorage(page);
            }
            await page.reload();
            await input.pressSequentially("Milk");
            await page.locator('span:text-is("Milk")').waitFor();
            await settled(page);
            withheld = Promise.withResolvers();
            await page.getByRole("button", { name: "Add item" }).click();
            const end = await withheld.promise;
            withheld = undefined;
            const description = "**/.well-known/cf-server*";
            await page.route(
              description,
              (route) => route.fulfill({ status: 200, body: "{}" }),
            );
            end();
            const kept = page.getByText("kept on this page");
            const again = page.getByRole("button", { name: "Reconnect" });
            if (!stored) {
              await page.getByRole("button", {
                name: "Continue without saving",
              })
                .click();
            }
            await again.waitFor();
            expect(await page.locator("dialog").count()).toBe(0);
            expect(await kept.count()).toBe(stored ? 1 : 0);
            await page.unroute(description);
            await again.click();
            await input.waitFor();
            const milk = page.locator('p:text-is("Milk")');
            if (stored) await milk.waitFor();
            expect(await milk.count()).toBe(stored ? 1 : 0);
          },
        );
      });
    }
  }
  it("shows its own message and navigation over a view that tries to cover them", async () => {
    await exerciseInstance(
      new URL("./covering-view.fixture.tsx", import.meta.url),
      async (page) => {
        await page.getByRole("button", { name: "grant…" }).press("Enter");
        const messages = page.locator(".row-messages");
        const message = messages.getByRole("alert").locator("p");
        await message.waitFor();
        const inSight = async () => {
          for (const own of [message, page.locator("nav a").first()]) {
            expect(
              await own.evaluate((element) => {
                const { x, y, width, height } = element.getBoundingClientRect();
                const top = document.elementFromPoint(
                  x + width / 2,
                  y + height / 2,
                );
                return element.contains(top);
              }),
            ).toBe(true);
          }
        };
        await inSight();
        expect(await page.evaluate(() => scrollY)).toBe(0);
        const scrolled = await page.evaluate(() => {
          document.querySelector<HTMLElement>(".row-shell > main")!.style
            .minHeight = "3000px";
          scrollTo(0, 1000);
          return scrollY;
        });
        expect(scrolled).toBe(1000);
        await inSight();
        // While a notice hides the page, a message stands beside it.
        const hidden = await page.evaluate(() => {
          const notice = document.createElement("section");
          notice.className = "row-interruption";
          document.body.append(notice);
          const selector = ".row-shell:not(:has(~ .row-interruption)) > nav";
          const found = document.body.querySelector(selector);
          notice.remove();
          return !found && !!document.body.querySelector(selector);
        });
        expect(hidden).toBe(true);
        await messages.getByRole("button", { name: "Dismiss" }).click();
        await message.waitFor({ state: "detached" });
      },
    );
  });
  it("keeps the row that a handler chose from a stored list", async () => {
    await exerciseInstance(
      new URL("./chosen-row.fixture.tsx", import.meta.url),
      async (page) => {
        await page.getByRole("button", { name: "Plant" }).click();
        await page.getByRole("button", { name: "Choose" }).click();
        await page.getByRole("button", { name: "Choose", pressed: true })
          .waitFor();
        await page.getByRole("button", { name: "Water" }).click();
        await page.locator('p:text-is("Tulip, watered")').waitFor();
      },
    );
  });

  it("opens and reloads a link without the deployment, and shortens one that names it (ADDR-21)", async () => {
    await exerciseInstance(
      new URL("./session-list.fixture.tsx", import.meta.url),
      async (page) => {
        const add = page.getByRole("button", { name: "Add item" });
        await add.waitFor();
        const { href, origin, host, pathname } = new URL(page.url());
        expect(pathname).toMatch(/^\/did:peer:[^/]+\/cfrow1:[0-9a-f]{64}$/);
        const response = await page.reload();
        expect(response?.status()).toBe(200);
        await add.waitFor();
        expect(page.url()).toBe(href);

        const full = encodeURIComponent("cf://" + host + pathname);
        const more = "?panel=history#topic=1";
        const entries = await page.evaluate(() => history.length);
        await page.goto(origin + "/" + full + more);
        await add.waitFor();
        expect(page.url()).toBe(href + more);
        expect(await page.evaluate(() => history.length)).toBe(entries + 1);

        await page.goto(origin + "/.embed/" + full);
        await add.waitFor();
        expect(page.url()).toBe(origin + "/.embed" + pathname);
        await page.reload();
        await add.waitFor();
      },
    );
  });
  it("shares the open topic with the page's URL in both directions (T-CLIENT-36)", async () => {
    await exerciseInstance(
      new URL("../../../patterns/apps/topics/ui.tsx", import.meta.url),
      async (page) => {
        const fragment = () => new URL(page.url()).hash;
        const heading = (text: string) =>
          page.getByRole("heading", { name: text, exact: true });
        const file = async (title: string) => {
          await page.getByLabel("Title").locator("input").fill(title);
          await page.getByLabel("Body").locator("input").fill("Text");
          await page.getByRole("button", { name: "File Topic", exact: true })
            .click();
          await page.getByRole("button", { name: title + " · " }).waitFor();
        };
        await page.getByText("New Topic", { exact: true }).click();
        await file("Lunch");
        await file("Dinner");

        const entries = await page.evaluate(() => history.length);
        await page.getByRole("button", { name: "#1 Lunch · " }).click();
        await heading("#1 Lunch").waitFor();
        await page.waitForURL(/#topic=1$/);
        await page.getByRole("button", { name: "#2 Dinner · " }).click();
        await heading("#2 Dinner").waitFor();
        await page.waitForURL(/#topic=2$/);
        expect(await page.evaluate(() => history.length)).toBe(entries);

        await page.reload();
        await heading("#2 Dinner").waitFor();
        expect(fragment()).toBe("#topic=2");

        const peer = await page.context().newPage();
        await peer.goto(page.url().replace("topic=2", "topic=1"));
        await peer.getByRole("heading", { name: "#1 Lunch", exact: true })
          .waitFor();
        expect(new URL(peer.url()).hash).toBe("#topic=1");
        await peer.close();
        expect(fragment()).toBe("#topic=2");

        // The search text is private and stays out of the URL.
        await page.getByLabel("Search").locator("input").fill("lunch");
        await page.getByRole("button", { name: "#2 Dinner · " }).waitFor({
          state: "hidden",
        });
        await page.getByRole("button", { name: "#1 Lunch · " }).click();
        await page.waitForURL(/#topic=1$/);

        // A link pasted into the open page changes only the fragment.
        await page.goto(page.url().replace("topic=1", "topic=2"));
        await heading("#2 Dinner").waitFor();

        for (const text of ["nonsense", "0x2"]) {
          await page.goto(page.url().replace(/topic=.*/, "topic=" + text));
          await page.getByText("Select a topic to read the discussion.")
            .waitFor();
          // Nothing was displayed in its place, so the text stays until the
          // next selection.
          expect(fragment()).toBe("#topic=" + text);
        }
        await page.getByRole("button", { name: "#1 Lunch · " }).click();
        await page.waitForURL(/#topic=1$/);
      },
      false,
      ["audit.ts", "board.ts"],
    );
  });
});
