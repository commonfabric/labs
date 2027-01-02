/** Drives the compiled row shell and its Wasm core in a fresh Chrome profile. */

import { readBrowserDevice } from "./row-device.fixture.ts";
import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";
import { dirname, join } from "@std/path";
// deno-lint-ignore no-external-import -- Deno's own SQLite needs no download.
import { DatabaseSync } from "node:sqlite";

import { didFromDigest, spaceDigest } from "@commonfabric/lib-shell/row";

import {
  type Bytes,
  decodeControl,
  decodeServerMessage,
  decodeSettled,
  decodeTextEdit,
  encodeControl,
  encodeMessage,
  encodeSettled,
  type EndSession,
  FrameReader,
  FrameWriter,
  spaceArguments,
  spaceVerbs,
  textHandler,
  viewRefusalMessage,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  chrome,
  type Page,
  type WebSocketRoute,
} from "../../client/integration/browser.ts";
import { board, show } from "../../client/integration/board.ts";
import {
  createSpace,
  instantiate,
} from "../../client/integration/directory.ts";
import { RowDriver } from "../../client/src/driver/mod.ts";
import { hasRoute, routeFrame } from "../../client/src/protocol/codec.ts";
import {
  browserFrame,
  commitGesture,
} from "../../client/scripts/browser-transfers.ts";
import { spaceDatabase, spacePath } from "../../client/scripts/space-path.ts";
import {
  decodeDelegation,
  didFromPublicKey,
  encodeRevocation,
  SigningKey,
  signRevocation,
} from "../../client/src/identity/mod.ts";
import { decodeSigned } from "../../client/src/trusted/interaction.ts";
import { rowLocation } from "../src/row/mod.ts";
import {
  installBuild,
  installWorkerHold,
  invite,
  releaseWorker,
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
                  const msg = decodeServerMessage(browserFrame(payload));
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

/** The server that a page uses, for a test that acts beside the page. */
interface ServerOfPage {
  url: string;
  identity: string;

  /** The directory that holds the server's files. */
  root: string;

  /** The key of the person who signed in. */
  owner: SigningKey;
}

/** Refuses chosen sessions of a page, and counts what the others do. */
function refuseSessions(page: Page) {
  let refusals = 0;
  let alternating = false;
  let turn = 0;
  const counts = { refused: 0, created: 0, lostBeforeOpening: 0 };
  const refuses = () => {
    if (alternating ? turn++ % 2 : !refusals) return false;
    if (!alternating) refusals--;
    counts.refused++;
    return true;
  };
  let live: WebSocketRoute | undefined;
  const refusal = Buffer.from(encodeControl({
    kind: "refused",
    reason: "unavailable",
    features: [],
    retryAfterMs: 300,
  }));
  const ready = page.routeWebSocket(/\/ws$/, (route) => {
    if (refuses()) {
      route.send(refusal);
      route.close();
      return;
    }
    live = route;
    const server = route.connectToServer();
    route.onMessage((message) => {
      const bytes = new Uint8Array(message as Buffer);
      // Message 30 opens another session on this connection.
      if (bytes[5] === 30 && refuses()) {
        route.send(refusal);
        return;
      }
      // Message 26 creates a space.
      if (bytes[5] === 26) counts.created++;
      server.send(message);
    });
    route.onClose(() => {
      if (refusals) counts.lostBeforeOpening++;
      server.close();
    });
  });
  return Object.assign(counts, {
    ready,
    next(count: number) {
      alternating = false;
      refusals = count;
    },
    alternate() {
      alternating = true;
    },
    /** Ends the sessions of the newest connection that was not refused. */
    end() {
      live!.send(Buffer.from(
        encodeControl({ kind: "closing", reason: "authority" }),
      ));
    },
  });
}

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
    call: (verb: string) => Promise<void>,
    disconnects: () => number,
    server: ServerOfPage,
  ) => Promise<{ redrawn: number } | void>,
  standalone = false,
  imports: readonly string[] = [],
  otherQuota?: number,
) {
  const owner = ownerWithSeed();
  await withDirectory(
    owner.key,
    owner.key.did,
    async (deployment, _, assets) => {
      const { route, file, space, instance, update } = await placeInstance(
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
        let disconnects = 0;
        page.on("websocket", (socket) => {
          socket.on("close", () => disconnects++);
          socket.on("framereceived", ({ payload }) => {
            if (typeof payload === "string") return;
            const message = decodeServerMessage(browserFrame(payload));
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
        let redrawn = 0;
        page.on("console", (message) => {
          if (message.text().includes("was drawn again")) redrawn++;
        });
        const expected = await visit(
          page,
          file,
          update,
          async (verb) => {
            const driver = await RowDriver.connectDirectory(
              deployment.url,
              owner.key,
              deployment.identity,
              space,
            );
            try {
              const target = await driver.describe(instance);
              const { id } = target.exports.find((e) => e.name === verb)!;
              const outcome = await driver.call(id, spaceArguments(new Map()), {
                instance,
                planHash: target.planHash,
              });
              expect(outcome.kind).toBe("committed");
            } finally {
              await driver.close();
            }
          },
          () => disconnects,
          { ...deployment, root: dirname(assets), owner: owner.key },
        );
        expect({ redrawn }).toEqual(expected ?? { redrawn: 0 });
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
    otherQuota,
  );
}

/** Where a test ends or stalls a connection, and the message that ends it. */
type Cut =
  /** The transport closes before the server has answered the device. */
  | {
    before: "welcome";
    message?: Extract<EndSession, { kind: "refused" }> | Buffer;
  }
  /**
   * The server ends the session that it has just opened. Without a message it
   * keeps the connection and sends nothing more.
   */
  | {
    after: "welcome";
    message?: Extract<EndSession, { kind: "closing" }> | Buffer;
  };

/** A message that ends a session with a reason that no version defines. */
function unknownEnd(kind: EndSession["kind"], retryAfterMs?: number) {
  const [bytes, other] = kind === "closing"
    ? (["restart", "expired"] as const).map((reason) =>
      encodeControl({ kind, reason, retryAfterMs })
    )
    : (["features", "unavailable"] as const).map((reason) =>
      encodeControl({ kind, reason, features: [], retryAfterMs })
    );
  // The two messages differ only in the number of the reason.
  bytes[bytes.findIndex((byte, i) => byte !== other[i])] = 200;
  return Buffer.from(bytes);
}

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
 * page sent on any of them. An action for which `arrives` returns false does not
 * reach the server.
 */
async function cutConnections(
  page: Page,
  cuts: Iterable<Cut> = [],
  edit: (bytes: string | Buffer) => string | Buffer | undefined = (bytes) =>
    bytes,
  arrives: (action: { id: string; instance: string }) => boolean = () => true,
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
          const action = {
            id: event.clientEventId.toHex(),
            instance: event.target.instance.toHex(),
          };
          actions.push(action);
          if (!arrives(action)) return;
        }
      }
      server.send(bytes);
    });
    server.onMessage((bytes) => {
      if (ended) return;
      // Edits inspect CRAB frames. Keep the original wire packet when the
      // probe only observed the delivery.
      const frame = typeof bytes !== "string" && bytes[0] === 0
        ? Buffer.from(browserFrame(bytes))
        : bytes;
      const reply = !cut || typeof frame === "string"
        ? undefined
        : decodeControl(new Uint8Array(frame));
      if (!cut || reply?.kind !== "welcome") {
        const edited = edit(frame);
        if (edited !== undefined) {
          socket.send(edited === frame ? bytes : edited);
        }
        return;
      }
      ended = true;
      if ("after" in cut) socket.send(bytes);
      if (cut.message) {
        socket.send(
          cut.message instanceof Uint8Array
            ? cut.message
            : Buffer.from(encodeControl(cut.message)),
        );
      }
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
      [250, 500, 1000, 2000, 4000].forEach((least, i) =>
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
        expect([opened.length, workers]).toEqual([2, 1]);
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

  for (const replaced of [false, true]) {
    const change = replaced
      ? "the worker draws another screen"
      : "a new row comes before it";
    it(`sends a press on the server's drawing to its own row if ${change}`, async () => {
      const source = new URL("./newest-first.fixture.tsx", import.meta.url);
      await exerciseInstance(source, async (page) => {
        const add = page.getByRole("button", { name: "Add" });
        const tasks = page.locator("p", { hasText: "Task" });
        const press = page.getByRole("button", { name: "Press 2" });
        // The page shows its own rows before the server has them. The server's
        // drawing has only stored rows, and so does another tab.
        const stored = async (row: string) => {
          const reader = await page.context().newPage();
          await reader.goto(page.url());
          await reader.getByText(row).waitFor();
          await reader.close();
        };
        await add.click();
        await page.getByText("Task 1: 0").waitFor();
        await add.click();
        await page.getByText("Task 2: 0").waitFor();
        await stored("Task 2: 0");

        let drawing: Uint8Array<ArrayBuffer> | undefined;
        let old: Uint8Array<ArrayBuffer> | undefined;
        let newer = Promise.withResolvers<void>();
        await cutConnections(page, [], (bytes) => {
          if (typeof bytes === "string") return bytes;
          const message = decodeServerMessage(new Uint8Array(bytes));
          if (message.kind === "frame" && message.deltas.length) {
            newer.resolve();
          }
          if (message.kind !== "first" || !message.changes) return bytes;
          drawing = message.changes;
          return old
            ? Buffer.from(encodeMessage({ ...message, changes: old }))
            : bytes;
        });
        await page.reload();
        await press.waitFor();
        if (replaced) {
          // The next drawing is older than its rows. In the worker's screen
          // the new row has the number of the pressed one.
          await add.click();
          await page.getByText("Task 3: 0").waitFor();
          await stored("Task 3: 0");
          old = drawing;
        }
        expect(drawing).toBeDefined();

        const core = Promise.withResolvers<void>();
        await page.route("**/*.wasm", async (route) => {
          await core.promise;
          await route.continue();
        });
        await page.reload();
        await press.waitFor();
        expect(await tasks.allInnerTexts()).toEqual(["Task 2: 0", "Task 1: 0"]);
        if (!replaced) {
          const other = await page.context().newPage();
          await other.goto(page.url());
          newer = Promise.withResolvers();
          await other.getByRole("button", { name: "Add" }).click();
          await other.getByText("Task 3: 0").waitFor();
          await newer.promise;
        }
        await press.click();
        core.resolve();
        // The local press and the other tab's insertion can appear in either order.
        await page.getByText("Task 2: 1").waitFor();
        await page.getByText("Task 3: 0").waitFor();
        expect(await tasks.allInnerTexts()).toEqual([
          "Task 3: 0",
          "Task 2: 1",
          "Task 1: 0",
        ]);
        expect(await page.getByRole("alert").count()).toBe(0);
        return { redrawn: replaced ? 1 : 0 };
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
      await page.getByRole("button", {
        name: "Reconnect",
        exact: true,
      }).click();
      await page.locator("cf-input input").waitFor();
    });
  });

  it("sends an event that the server cannot read once, and waits for the person", async () => {
    await exerciseInstance(draft, async (page) => {
      await page.locator("cf-input input").waitFor();
      let connections = 0;
      let spoiled = true;
      const answered = Promise.withResolvers<void>();
      const sent: string[] = [];
      const reasons: (number | undefined)[] = [];
      await page.routeWebSocket(/\/ws$/, (socket) => {
        connections++;
        const server = socket.connectToServer();
        socket.onMessage((bytes) => {
          if (typeof bytes !== "string" && bytes[5] === 41 && spoiled) {
            const event = decodeSigned(new Uint8Array(bytes));
            // The shell's own events have the authority of an export.
            if (
              event.kind === "event" && event.authority.kind === "ordinary"
            ) {
              sent.push(event.clientEventId.toHex());
              // The signature no longer covers the event.
              bytes = Buffer.from(bytes);
              bytes[bytes.indexOf(event.clientEventId)] ^= 1;
            }
          }
          server.send(bytes);
        });
        server.onMessage((bytes) => {
          if (typeof bytes !== "string") {
            const frame = browserFrame(bytes);
            if (frame[5] === 5 && !spoiled) answered.resolve();
            if (frame[5] === 19) reasons.push(frame.at(-1));
          }
          socket.send(bytes);
        });
      });
      await page.reload();
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.getByText("Session ended (protocol).").waitFor();
      expect(reasons).toEqual([4]);
      expect(connections).toBe(1);
      expect(sent).toHaveLength(1);

      spoiled = false;
      await page.getByRole("button", {
        name: "Reconnect",
        exact: true,
      }).click();
      await answered.promise;
      expect(connections).toBe(2);
      expect(reasons).toEqual([4]);
    });
  });

  describe("three actions of which the server cannot read the second", () => {
    const source = new URL("./three-items.fixture.tsx", import.meta.url);
    const items = (page: Page) => page.locator("main p").allInnerTexts();

    /**
     * Makes the three actions while the page has no connection, and lets it
     * connect. The second action is damaged each time that the page sends it.
     */
    async function press(page: Page) {
      const add = page.getByRole("button", { name: "Add milk" });
      await add.waitFor();
      const found = Promise.withResolvers<void>();
      const sockets: WebSocketRoute[] = [];
      const connections: string[][] = [];
      const known: string[] = [];
      await page.routeWebSocket(/\/ws$/, (socket) => {
        sockets.push(socket);
        const sent: string[] = [];
        connections.push(sent);
        const server = socket.connectToServer();
        socket.onMessage((bytes) => {
          if (typeof bytes !== "string" && bytes[5] === 41) {
            const event = decodeSigned(new Uint8Array(bytes));
            if (
              event.kind === "event" && event.authority.kind === "ordinary"
            ) {
              const id = event.clientEventId.toHex();
              if (!known.includes(id)) known.push(id);
              const name = ["milk", "bread", "eggs"][known.indexOf(id)];
              sent.push(name);
              if (name === "bread") {
                // The signature no longer covers the event.
                bytes = Buffer.from(bytes);
                bytes[bytes.indexOf(event.clientEventId)] ^= 1;
              }
            }
          }
          server.send(bytes);
        });
      });
      await page.reload();
      await add.waitFor();
      await page.evaluate(() =>
        (globalThis as typeof globalThis & {
          commonfabric: { viewSettled(): Promise<void> };
        }).commonfabric.viewSettled()
      );
      await page.route("**/.well-known/cf-server", async (route) => {
        await found.promise;
        await route.continue();
      });
      await Promise.all(sockets.map((socket) => socket.close()));
      await page.getByText("Connection interrupted.").waitFor();
      for (const name of ["Add milk", "Add bread", "Add eggs"]) {
        await page.getByRole("button", { name }).click();
      }
      expect(connections.flat()).toEqual([]);
      found.resolve();

      /** The names of the actions in the page's storage, oldest first. */
      const saved = async () => {
        const ids = await page.evaluate(() =>
          new Promise<string[]>((resolve, reject) => {
            const open = indexedDB.open("cf.row");
            open.onerror = () => reject(open.error);
            open.onsuccess = () => {
              const store = open.result.transaction("records")
                .objectStore("records");
              const all = store.getAll(
                IDBKeyRange.bound("cf.pending.", "cf.pending/"),
              );
              all.onerror = () => reject(all.error);
              all.onsuccess = () => {
                open.result.close();
                resolve(all.result.flat().map((a) => a.clientEventId));
              };
            };
          })
        );
        return ids.map((id) => ["milk", "bread", "eggs"][known.indexOf(id)]);
      };
      return { connections, saved };
    }

    it("keeps all of them until the person gives them up, and does not send them again", async () => {
      await exerciseInstance(source, async (page) => {
        const { connections, saved } = await press(page);
        const asked: string[] = [];
        page.on("dialog", (dialog) => {
          asked.push(dialog.type());
          return dialog.accept();
        });
        const ended = page.getByText("Session ended (protocol).");
        await ended.waitFor();
        expect(connections.at(-1)).toEqual(["milk", "bread", "eggs"]);

        const loaded = page.waitForEvent("load");
        await page.getByRole("button", { name: "Reconnect", exact: true })
          .click();
        await loaded;
        await ended.waitFor();
        expect(connections.at(-1)).toContain("bread");

        const list = page.getByRole("dialog");
        const without = page.getByRole("button", {
          name: "Reconnect without these changes",
        });
        const opened = connections.length;
        await without.click();
        const listed = await list.getByRole("listitem").allTextContents();
        // The key acts on the button that has the focus.
        await page.keyboard.press("Enter");
        await list.waitFor({ state: "detached" });
        expect(connections).toHaveLength(opened);

        await without.click();
        expect(await list.getByRole("listitem").allTextContents())
          .toEqual(listed);
        const before = await saved();
        expect(before.slice(-2)).toEqual(["bread", "eggs"]);
        // The next page cannot connect yet, so it sends and settles nothing.
        const find = Promise.withResolvers<void>();
        await page.route("**/.well-known/cf-server", async (route) => {
          await find.promise;
          await route.continue();
        });
        const reopened = page.waitForEvent("load");
        await list.getByRole("button", { name: "Give up these changes" })
          .click();
        await reopened;
        const kept = await saved();
        expect(kept).not.toContain("bread");
        expect(kept).not.toContain("eggs");
        expect(listed).toEqual(
          before.filter((name) => !kept.includes(name)).map((name) =>
            "Add " + name
          ),
        );
        find.resolve();
        await page.locator('p:text-is("Milk")').waitFor();
        await page.reload();
        await page.locator('p:text-is("Milk")').waitFor();
        expect(await items(page)).toEqual(["Milk"]);
        expect(connections.slice(opened).flat()).toEqual([]);
        // The browser does not ask about changes that the person gave up.
        expect(asked).toEqual([]);
      });
    });
  });

  for (const kind of ["closing", "refused"] as const) {
    const cut = (retryAfterMs?: number): Cut => {
      const message = unknownEnd(kind, retryAfterMs);
      return kind === "closing"
        ? { after: "welcome", message }
        : { before: "welcome", message };
    };

    it(`stops after a \`${kind}\` with an unknown reason, and waits for the person (T-CONN-18)`, async () => {
      await exerciseInstance(draft, async (page) => {
        await page.locator("cf-input input").waitFor();
        const { opened } = await cutConnections(
          page,
          Array.from({ length: 100 }, () => cut()),
        );
        await page.clock.install();
        await page.reload();
        await page.getByText(/Session ended|Connection interrupted/).first()
          .waitFor();
        // Longer than the longest wait between two attempts.
        for (let i = 0; i < 12; i++) {
          await page.clock.runFor(5_000);
          await page.evaluate(() => fetch("/.well-known/cf-server"));
        }
        expect(opened).toHaveLength(1);
        await page.getByText("Session ended (unknown).").waitFor();
        expect(await page.getByRole("button", { name: "Reconnect" }).count())
          .toBe(1);
      });
    });

    it(`connects again after a \`${kind}\` with an unknown reason that states a time (T-CONN-18)`, async () => {
      await exerciseInstance(draft, async (page) => {
        await page.locator("cf-input input").waitFor();
        const { opened } = await cutConnections(page, [cut(2_000)]);
        await page.reload();
        await page.locator("cf-input input").waitFor();
        expect(opened).toHaveLength(2);
        expect(gaps(opened)[0]).toBeGreaterThanOrEqual(2_000);
      });
    });
  }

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

  it("keeps an action whose outcome is of an unknown kind, and goes on (T-CONN-19)", async () => {
    await exerciseInstance(list, async (page) => {
      const input = page.locator("cf-input input");
      await input.waitFor();
      let press: string | undefined;
      let asked = 0;
      const connection = await cutConnections(page, [], (bytes) => {
        if (typeof bytes === "string" || !press) return bytes;
        if (bytes[5] === 25) {
          asked++;
          const reply = decodeSettled(new Uint8Array(bytes));
          return Buffer.from(
            encodeSettled({ ...reply, state: { kind: "unknown" } }),
          );
        }
        if (bytes[5] !== 5) return bytes;
        const frame = decodeServerMessage(new Uint8Array(bytes));
        if (frame.kind !== "frame") return bytes;
        const outcomes = frame.outcomes.map((outcome) =>
          outcome.clientEventId === press
            ? { kind: "unknown", clientEventId: press } as const
            : outcome
        );
        return Buffer.from(encodeMessage({ ...frame, outcomes }));
      });
      const { actions, opened, sockets } = connection;
      await page.reload();
      const add = async (title: string) => {
        await input.fill(title);
        await page.locator(`span:text-is("${title}")`).waitFor();
        await page.getByRole("button", { name: "Add item" }).click();
      };
      const item = (title: string) => page.locator(`p:text-is("${title}")`);
      const settled = () =>
        page.evaluate(() =>
          (globalThis as typeof globalThis & {
            commonfabric: { viewSettled(): Promise<void> };
          }).commonfabric.viewSettled()
        );
      const message = page.getByText(
        "The action may or may not have been saved.",
      );

      await input.pressSequentially("Milk");
      await page.locator('span:text-is("Milk")').waitFor();
      await settled();
      // The next action that the page sends to the pattern is the press.
      const instance = new URL(page.url()).pathname.split("cfrow1:")[1];
      const before = actions.length;
      const isPress = Promise.withResolvers<void>();
      const push = actions.push.bind(actions);
      actions.push = (action) => {
        if (action.instance === instance && !press) {
          press = action.id;
          isPress.resolve();
        }
        return push(action);
      };
      await page.getByRole("button", { name: "Add item" }).click();
      await isPress.promise;
      await message.waitFor();
      await item("Milk").waitFor();
      await settled();
      // The page took back what it had predicted, so the draft is there again.
      expect(await input.inputValue()).toBe("Milk");
      await add("Bread");
      await item("Bread").waitFor();
      expect(await page.getByText("Session ended").count()).toBe(0);
      expect(opened).toHaveLength(1);
      expect(asked).toBe(0);

      // The next session asks once, and gets an answer that is unknown too.
      await sockets[0].close();
      await add("Eggs");
      await item("Eggs").waitFor();
      await settled();
      expect(opened).toHaveLength(2);
      expect(asked).toBe(1);
      expect(await page.locator("section > p").allTextContents())
        .toEqual(["Milk", "Bread", "Eggs"]);
      expect(actions.slice(before).filter(({ id }) => id === press))
        .toHaveLength(1);
    });
  });

  for (
    const when of [
      "opens",
      "subscribes again",
      "subscribes again without an action that it sent",
    ] as const
  ) {
    it(`says that the server refused a view for an unknown reason when it ${when} (T-CONN-19)`, async () => {
      await exerciseInstance(list, async (page) => {
        const input = page.locator("cf-input input");
        await input.waitFor();
        const again = when !== "opens";
        // Whether the server has saved the action when the page asks about it.
        const saved = when === "subscribes again";
        let refusing = !again;
        // Whether the answers on the first connection are lost.
        let losing = false;
        let instance: string | undefined;
        let press: string | undefined;
        const lost = Promise.withResolvers<void>();
        // What the server says about the actions that the page asks about.
        const answers: string[] = [];
        // The answer about the earlier action, which comes before the view. It
        // changes places with the refusal, and their numbers do too.
        let answer: ReturnType<typeof decodeSettled> | undefined;
        // What the server sends after the refusal waits with it.
        const held: (string | Buffer)[] = [];
        const refusal = Promise.withResolvers<Buffer>();
        let withheld = false;
        let refused = false;
        const connection = await cutConnections(page, [], (bytes) => {
          if (typeof bytes === "string") return bytes;
          if (losing && opened.length === 1) {
            const reply = bytes[5] === 5
              ? decodeServerMessage(new Uint8Array(bytes))
              : undefined;
            if (
              reply?.kind === "frame" &&
              reply.outcomes.some((o) => o.clientEventId === press)
            ) lost.resolve();
            return;
          }
          if (bytes[5] === 25) {
            answers.push(decodeSettled(new Uint8Array(bytes)).state.kind);
          }
          if (!refusing || refused) return bytes;
          if (withheld) {
            held.push(bytes);
            return;
          }
          if (bytes[5] === 25) {
            answer = decodeSettled(new Uint8Array(bytes));
            return;
          }
          if (bytes[5] !== 4) return bytes;
          const first = decodeServerMessage(new Uint8Array(bytes));
          if (first.kind !== "first") return bytes;
          const { subId, requestId } = first;
          const seq = answer?.seq ?? first.seq;
          if (answer) {
            held.push(
              Buffer.from(encodeSettled({ ...answer, seq: first.seq })),
            );
          }
          withheld = true;
          refusal.resolve(Buffer.from(encodeMessage({
            kind: "refusal",
            seq,
            subId,
            requestId,
            reason: "refused",
            code: "unknown",
          })));
        }, (action) => {
          if (!losing || press || action.instance !== instance) return true;
          press = action.id;
          if (!saved) lost.resolve();
          return saved;
        });
        const { opened, sockets } = connection;
        const add = async (title: string) => {
          await input.fill(title);
          await page.locator(`span:text-is("${title}")`).waitFor();
          await page.getByRole("button", { name: "Add item" }).click();
        };
        await page.clock.install();
        await page.reload();
        const message = page.getByText(
          viewRefusalMessage(undefined, "unknown"),
        );
        const sessions = again ? 2 : 1;
        if (again) {
          await input.fill("Milk");
          await page.locator('span:text-is("Milk")').waitFor();
          await page.evaluate(() =>
            (globalThis as typeof globalThis & {
              commonfabric: { viewSettled(): Promise<void> };
            }).commonfabric.viewSettled()
          );
          // This action or its answer is lost.
          instance = new URL(page.url()).pathname.split("cfrow1:")[1];
          losing = true;
          await page.getByRole("button", { name: "Add item" }).click();
          await lost.promise;
          refusing = true;
          await sockets[0].close();
          // The page keeps this action until it has a view again.
          await refusal.promise;
          await add("Bread");
          expect(await message.count()).toBe(0);
        }
        const bytes = await refusal.promise;
        sockets[sessions - 1].send(bytes);
        await message.waitFor();
        // The page learns about the first action, and can go on with the second
        // one, when the view is gone.
        // Replies to reads triggered by the refusal follow the held frames.
        for (const next of held) sockets[sessions - 1].send(next);
        refused = true;
        // Longer than the longest wait between two attempts.
        for (let i = 0; i < 12; i++) {
          await page.clock.runFor(5_000);
          await page.evaluate(() => fetch("/.well-known/cf-server"));
        }
        expect(await page.getByText("Session ended").count()).toBe(0);
        expect(await input.count()).toBe(0);
        expect(opened).toHaveLength(sessions);

        // The next session opens the address again. It asks about the first
        // action only if the server had not saved it.
        const before = answers.length;
        if (again) expect(answers).toContain(saved ? "found" : "not-recorded");
        await sockets[sessions - 1].close();
        await input.waitFor();
        expect(opened).toHaveLength(sessions + 1);
        if (again) {
          await page.locator('p:text-is("Bread")').waitFor();
          expect(await page.locator("section > p").allTextContents())
            .toEqual(["Milk", "Bread"]);
        }
        expect(answers.slice(before)).toEqual(
          again && !saved ? ["not-recorded"] : [],
        );
      });
    });
  }

  it("keeps an action of the earlier visit while the server refuses the view", async () => {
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
        let refusing = true;
        const later = await cutConnections(page, [{
          before: "welcome",
          message: {
            kind: "refused",
            reason: "update-required",
            features: [],
          },
        }], (bytes) => {
          if (typeof bytes === "string" || bytes[5] !== 4 || !refusing) {
            return bytes;
          }
          const first = decodeServerMessage(new Uint8Array(bytes));
          if (first.kind !== "first") return bytes;
          const { seq, subId, requestId } = first;
          return Buffer.from(encodeMessage({
            kind: "refusal",
            seq,
            subId,
            requestId,
            reason: "refused",
          }));
        });
        await Promise.all(earlier.sockets.map((socket) => socket.close()));
        await page.getByText("Connection interrupted.").waitFor();
        await page.getByRole("button", { name: "Add item" }).click();
        const reloaded = page.waitForEvent("load");
        back.resolve();
        await reloaded;
        await page.getByText(viewRefusalMessage()).waitFor();

        // The server shows the view again.
        refusing = false;
        await later.sockets.at(-1)!.close();
        const item = page.locator('p:text-is("Milk")');
        await item.waitFor();
        expect(await item.count()).toBe(1);
      },
    );
  });

  it("keeps the press that the busy worker has when the session ends (CONN-21)", async () => {
    await exerciseInstance(list, async (page) => {
      const input = page.locator("cf-input input");
      await input.waitFor();
      await page.addInitScript(installWorkerHold);
      const { sockets } = await cutConnections(page);
      await page.reload();
      await input.fill("Milk");
      await page.locator('span:text-is("Milk")').waitFor();
      await page.evaluate("worker.held = []");
      await page.getByRole("button", { name: "Add item" }).click();
      for (const socket of sockets) {
        socket.send(Buffer.from(encodeControl({
          kind: "closing",
          reason: "features",
        })));
      }
      const reloaded = page.waitForEvent("load");
      await page.evaluate(releaseWorker);
      await reloaded;
      const item = page.locator('p:text-is("Milk")');
      await item.waitFor();
      expect(await item.count()).toBe(1);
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

  for (
    const [reason, message] of [
      ["authority", { kind: "closing", reason: "authority" }],
      ["unknown", unknownEnd("closing")],
    ] as const
  ) {
    const refused: Cut = { after: "welcome", message };
    it(`keeps an action through two sessions that end with the reason ${reason}, and sends it once after \`Reconnect\``, async () => {
      await exerciseInstance(list, async (page) => {
        const { later, found } = await pressWithoutConnection(page, [
          refused,
          refused,
        ]);
        found.resolve();
        const asked: string[] = [];
        page.on("dialog", (dialog) => {
          asked.push(dialog.type());
          return dialog.accept();
        });
        // A second click while the first one stores the actions does nothing.
        for (const clickCount of [2, 1]) {
          await page.getByText(`Session ended (${reason}).`).waitFor();
          // The person is on a history entry that does not name the tab.
          await page.evaluate(() => history.pushState(null, "", location.href));
          const loaded = page.waitForEvent("load");
          await page.getByRole("button", { name: "Reconnect" }).click({
            clickCount,
          });
          await loaded;
        }
        const item = page.locator('p:text-is("Milk")');
        await item.waitFor();
        expect(await item.count()).toBe(1);
        // The browser has no reason to ask, because the actions were stored.
        expect(asked).toEqual([]);
        expect(later.opened).toHaveLength(3);
        const instance = new URL(page.url()).pathname.split("cfrow1:")[1];
        const presses = later.actions.filter((action) =>
          action.instance === instance
        ).map((action) => action.id);
        expect(new Set(presses).size).toBe(presses.length);
      });
    });
  }

  for (
    const cut of [
      {
        before: "welcome",
        message: { kind: "refused", reason: "update-required", features: [] },
      },
      { after: "welcome", message: { kind: "closing", reason: "features" } },
    ] satisfies Cut[]
  ) {
    const { kind, reason } = cut.message;

    it(`loads the newest build once on repeated ${kind} ${reason}, and sends the action after \`Reconnect\` (CONN-21)`, async () => {
      await exerciseInstance(list, async (page) => {
        const { later, found } = await pressWithoutConnection(page, [cut, cut]);
        const loaded = page.waitForEvent("load");
        found.resolve();
        await loaded;
        await page.getByText("This page needs another version").waitFor();
        expect(later.opened).toHaveLength(2);
        await page.getByRole("button", { name: "Reconnect" }).click();
        const item = page.locator('p:text-is("Milk")');
        await item.waitFor();
        expect(await item.count()).toBe(1);
        expect(later.opened).toHaveLength(3);
      });
    });
  }

  it("loads the newest build once when each sign-in is told `update-required` (CONN-21)", async () => {
    await exerciseInstance(draft, async (page, key) => {
      const context = await page.context().browser()!.newContext();
      const guest = await context.newPage();
      const cut = {
        before: "welcome",
        message: { kind: "refused", reason: "update-required", features: [] },
      } satisfies Cut;
      const { opened } = await cutConnections(guest, [cut, cut, cut]);
      await guest.goto(page.url());
      const file = guest.getByLabel("Identity key file");
      const loaded = guest.waitForEvent("load");
      await file.setInputFiles(key);
      await loaded;
      await file.setInputFiles(key);
      // Each press asks the server once more, and never loads by itself again.
      for (const asked of [2, 3]) {
        await guest.getByText("This page needs another version").waitFor();
        expect(opened).toHaveLength(asked);
        await guest.getByRole("button", { name: "Reconnect" }).click();
        await file.setInputFiles(key);
      }
      await guest.locator("cf-input input").waitFor();
      await context.close();
    });
  });

  for (
    const [why, cuts, answer] of [
      ["Could not reconnect.", [], () => "{}"],
      ["Could not verify the replacement build.", [{
        before: "welcome",
        message: { kind: "refused", reason: "update-required", features: [] },
      }], (opened: number) => opened ? null : undefined],
    ] as const
  ) {
    it(`keeps an action after "${why}", and stays while the server gives no build`, async () => {
      await exerciseInstance(list, async (page) => {
        const { later, found } = await pressWithoutConnection(
          page,
          cuts,
          answer,
        );
        found.resolve();
        await page.getByText(why).waitFor();
        const opened = later.opened.length;
        const again = page.getByRole("button", {
          name: "Reconnect",
          exact: true,
        });
        await again.click();
        await page.locator("output").filter({ hasText: /./ }).waitFor();
        expect(await page.getByText(why).count()).toBe(1);
        expect(later.opened).toHaveLength(opened);
        await page.unroute("**/.well-known/cf-server");
        await again.click();
        const item = page.locator('p:text-is("Milk")');
        await item.waitFor();
        expect(await item.count()).toBe(1);
        expect(later.opened).toHaveLength(opened + 1);
      });
    });
  }

  for (const again of [false, true]) {
    const way = again
      ? "stores them when the person closes the list and presses `Reconnect` again"
      : "loads the page when the person chooses to go on without them";
    it("names the actions that it cannot store, and " + way, async () => {
      await exerciseInstance(list, async (page) => {
        await page.addInitScript(() => {
          const { put } = IDBObjectStore.prototype;
          IDBObjectStore.prototype.put = function (value, key) {
            if (
              String(key).startsWith("cf.pending.") &&
              !sessionStorage.getItem("hasSpace")
            ) throw new DOMException("Full", "QuotaExceededError");
            return put.call(this, value, key);
          };
        });
        const asked: string[] = [];
        page.on("dialog", (dialog) => {
          asked.push(dialog.type());
          return dialog.accept();
        });
        const { found } = await pressWithoutConnection(page, [{
          after: "welcome",
          message: { kind: "closing", reason: "authority" },
        }]);
        asked.length = 0;
        found.resolve();
        await page.getByText("Session ended (authority).").waitFor();
        // These changes did not end the session.
        expect(
          await page.getByText("Reconnect without these changes").count(),
        ).toBe(0);
        const reconnect = page.getByRole("button", {
          name: "Reconnect",
          exact: true,
        });
        await reconnect.click();
        const dialog = page.getByRole("dialog");
        await dialog.getByText("could not be saved").waitFor();
        const instance = new URL(page.url()).pathname.split("cfrow1:")[1];
        expect(await dialog.getByRole("listitem").last().textContent())
          .toContain("Add item");
        expect(await dialog.textContent()).not.toContain(instance);
        if (again) {
          for (const hasSpace of [false, true]) {
            await page.keyboard.press("Escape");
            await page.keyboard.press("Escape");
            await dialog.waitFor({ state: "hidden" });
            if (hasSpace) break;
            await reconnect.click();
            await dialog.getByText("could not be saved").waitFor();
          }
          await page.evaluate(() => sessionStorage.setItem("hasSpace", "yes"));
        }
        const loaded = page.waitForEvent("load");
        await (again
          ? reconnect
          : page.getByRole("button", { name: "Reload without saving" }))
          .click();
        await loaded;
        expect(asked).toEqual([]);
        await page.locator("cf-input input").waitFor();
        const item = page.locator('p:text-is("Milk")');
        if (again) await item.waitFor();
        expect(await item.count()).toBe(again ? 1 : 0);
      });
    });
  }
});

const list = new URL("./session-list.fixture.tsx", import.meta.url);

/**
 * Loads the page again, types a text, and presses "Add item" once the page has
 * lost its connection, so that the press waits. The page looks for the server
 * again when `found` resolves. `cuts` says how its connections end from then
 * on, and `later` records them. `answer` gets how many of them have opened, and
 * returns what the page gets for the server's description: a text, nothing for
 * the server's own answer, or `null` for no answer.
 */
async function pressWithoutConnection(
  page: Page,
  cuts: Iterable<Cut> = [],
  answer: (opened: number) => string | null | undefined = () => undefined,
) {
  const input = page.locator("cf-input input");
  await input.waitFor();
  const earlier = await cutConnections(page);
  await page.reload();
  await input.pressSequentially("Milk");
  await page.locator('span:text-is("Milk")').waitFor();
  const found = Promise.withResolvers<void>();
  const later = await cutConnections(page, cuts);
  await page.route("**/.well-known/cf-server", async (route) => {
    await found.promise;
    const body = answer(later.opened.length);
    if (body === null) await route.abort();
    else if (body) await route.fulfill({ status: 200, body });
    else await route.continue();
  });
  await Promise.all(earlier.sockets.map((socket) => socket.close()));
  await page.getByText("Connection interrupted.").waitFor();
  await page.getByRole("button", { name: "Add item" }).click();
  return { later, found };
}

/**
 * Installs a pattern and visits the root of its space, then another instance.
 * With `shows`, each of them shows a third instance first.
 */
async function visitRootAndInstance(
  source: string,
  shows: boolean,
  visit: (page: Page) => Promise<void>,
) {
  const owner = ownerWithSeed();
  await withDirectory(
    owner.key,
    owner.key.did,
    async ({ url, identity }, _, assets) => {
      const key = join(dirname(assets), "owner.key");
      await Deno.writeFile(key, owner.seed, { mode: 0o600 });
      const own = await board(url, identity, owner, source);
      const other = await own.create(false);
      if (shows) {
        const card = await own.create(false);
        for (const page of [own.root, other]) {
          await show(own.driver, page, card);
        }
      }
      await own.driver.close();
      const base = new URL(url);
      const space = didFromDigest(Uint8Array.fromHex(own.space));
      await chrome(async (page) => {
        for (const instance of ["~root", `cfrow1:${other}`]) {
          const address = `cf://${base.host}/${space}/${instance}`;
          await page.goto(rowLocation(base, { address, embed: false }).href);
          if (instance === "~root") {
            await page.getByLabel("Identity key file").setInputFiles(key);
          }
          await visit(page);
        }
      });
    },
    installBuild("../shell/src/row/start.ts"),
    false,
    {},
    "commonfabric-row-server",
    // The directory's space, the page's one, and the home of the visitor.
    3,
  );
}

/** Returns the edit of a shared text in a message of the page, if it has one. */
function editIn(bytes: Bytes) {
  // The page signs its events, which no other kind of message has.
  if (bytes[5] !== 41) return;
  const event = decodeSigned(bytes);
  if (event.kind !== "event" || event.target.handler !== textHandler) return;
  return { ...decodeTextEdit(event.arguments), session: event.sessionSlot };
}

/** The kinds of the server's messages that start with their number. */
const numbered = [4, 5, 6, 7, 10, 11, 21, 23, 25, 27, 29, 34, 36, 45];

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
  for (const shows of [false, true]) {
    const beside = shows ? " beside an instance" : "";
    it(`draws a part that keeps a session field${beside}`, async () => {
      const source = `
import {handler,pattern,UI,type Default,type InstanceRef,type PatternState,type PerSession} from "@commonfabric/pattern-language";
type Entry = {card: InstanceRef<{title: string}>};
type State = {title: Default<string,"Card">; cards: Default<Entry[],[]>};
const add = handler<Entry,State>(({card},s)=>{s.cards.push({card});});
type Open = {open: PerSession<Default<boolean,false>>};
const toggle = handler<void,Open>((_,s)=>{s.open=!s.open;});
const Details = pattern((s:PatternState<Open>)=>({
  [UI]: <button onClick={toggle(s)}>{s.open ? "Close" : "Open"}</button>
}));
export const Page = pattern((s:PatternState<State>)=>({
  title: s.title, add: add(s),
  [UI]: <main><Details/>${
        shows ? "{s.cards.map(({card})=><section>{card}</section>)}" : ""
      }</main>
}));`;
      await visitRootAndInstance(source, shows, async (page) => {
        const exact = true;
        const closed = page.getByRole("button", { name: "Open", exact });
        const open = page.getByRole("button", { name: "Close", exact });
        // The card on the page draws the part once more.
        await closed.nth(shows ? 1 : 0).waitFor();
        await closed.first().click();
        await open.waitFor();
        expect(await closed.count()).toBe(shows ? 1 : 0);
      });
    });
  }
  it("updates a part that shows the result of an instance without a view", async () => {
    const source = `
import {handler,pattern,UI,type Default,type InstanceRef,type JSX,type PatternState} from "@commonfabric/pattern-language";
const Greeting = pattern((s:PatternState<{name:string}>)=>({result:"Hello "+s.name}));
type Greets = InstanceRef<{result:string;[UI]?:JSX.Element}>;
const Shown = pattern((s:PatternState<{greeting:Greets}>)=>({[UI]:<p>{s.greeting.result}</p>}));
const Card = pattern((s:PatternState<{name:string}>)=>{
  const greeting = Greeting({name:s.name});
  return {[UI]:<section><Shown greeting={greeting}/></section>};
});
type State = {name:Default<string,"Ada">};
const rename = handler<void,State>((_,s)=>{s.name="Eve";});
export default pattern((s:PatternState<State>)=>({
  [UI]:<main><Card name={s.name}/><button onClick={rename(s)}>Rename</button></main>
}));`;
    await visitRootAndInstance(source, false, async (page) => {
      const first = page.getByText("Hello Ada", { exact: true });
      const renamed = page.getByText("Hello Eve", { exact: true });
      await first.waitFor();
      await page.getByRole("button", { name: "Rename", exact: true }).click();
      await renamed.waitFor();
      expect(await first.count()).toBe(0);
      await page.reload();
      await renamed.waitFor();
    });
  });
  it("keeps the session fields of two uses of a part apart", async () => {
    const source = `
import {handler,pattern,UI,type Default,type PatternState,type PerSession} from "@commonfabric/pattern-language";
type Open = {open: PerSession<Default<boolean,false>>};
type Count = {count: PerSession<Default<number,0>>};
const toggle = handler<void,Open>((_,s)=>{s.open=!s.open;});
const count = handler<void,Count>((_,s)=>{s.count+=1;});
const Part = pattern((s:PatternState<Open & Count>)=>({
  [UI]: <p>{s.open ? "open" : "closed"} {s.count}<button onClick={count(s)}>Count</button></p>
}));
const Own = pattern((_:PatternState<{}>)=>({[UI]: <section><Part/></section>}));
export default pattern((s:PatternState<Open>)=>({
  [UI]: <main><Part open={s.open}/><Own/><button onClick={toggle(s)}>Page</button></main>
}));`;
    await visitRootAndInstance(source, false, async (page) => {
      const parts = page.locator("p").filter({ hasText: "Count" });
      const shown = async (passed: string, own: string) => {
        await parts.nth(0).getByText(passed).waitFor();
        await parts.nth(1).getByText(own).waitFor();
      };
      const press = (name: string, nth = 0) =>
        page.getByRole("button", { name, exact: true }).nth(nth).click();
      await shown("closed 0", "closed 0");
      await press("Count", 1);
      await shown("closed 0", "closed 1");
      await press("Page");
      await shown("open 0", "closed 1");
      await press("Count");
      await press("Count");
      await shown("open 2", "closed 1");
      await press("Page");
      await shown("closed 2", "closed 1");
    });
  });
  it("keeps the person signed in while their Home is closed", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (
        page,
        _key,
        _update,
        _call,
        _disconnects,
        { url, identity, root, owner },
      ) => {
        const save = page.getByRole("button", { name: "Save draft" });
        const draft = page.locator("cf-input input");
        await save.waitFor();

        const home = spaceDigest(owner.did);
        const connect = () =>
          RowDriver.connectDirectory(url, owner, identity, home);
        let driver = await connect();
        const instance = await driver.spaceInstance();
        const revoke = () => {
          const statement = signRevocation(
            owner,
            owner.did,
            crypto.getRandomValues(new Uint8Array(16)),
          );
          return driver.event(
            spaceVerbs.revokeDelegation,
            spaceArguments(
              new Map([[1, {
                kind: "bytes",
                value: encodeRevocation(statement),
              }]]),
            ),
            undefined,
            { instance },
          );
        };
        // Home creates the journal tables on the first write. The page
        // can open before sign-in has recorded the device's delegation.
        expect((await driver.invoke(revoke())).kind).toBe("committed");
        const revocation = revoke();
        // The server can neither finish this write nor open the Home again. It
        // can still read which delegations are revoked.
        const journal = spacePath(root, "restore", home) + ".entries";
        using entries = new DatabaseSync(journal);
        // Sign-in can still be writing the Home. Wait for the journal's write
        // lock and install both triggers before the server can write again.
        entries.exec("PRAGMA busy_timeout = 5000; BEGIN IMMEDIATE");
        for (const table of ["statements", "bounds"]) {
          entries.exec(
            `CREATE TRIGGER full_${table} BEFORE INSERT ON ${table}
             BEGIN SELECT RAISE(ABORT,'No space left'); END;`,
          );
        }
        entries.exec("COMMIT");
        // This write closes the Home and ends the connection, unless the page
        // has written to the Home before it.
        const ended = { kind: "ended" } as const;
        const first = await driver.invoke(revocation).catch(() => ended);
        expect(["ended", "busy"]).toContain(first.kind);
        await driver.close();
        driver = await connect();
        expect((await driver.invoke(revocation)).kind).toBe("busy");
        await driver.close();

        await page.reload();
        await draft.pressSequentially("Milk");
        await page.locator('span:text-is("Milk")').waitFor();
        await save.click();
        await page.locator('p:text-is("Milk")').waitFor();
        expect(await page.getByText("Session ended").count()).toBe(0);
      },
      true,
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
  it("keeps the typed text when a new version of the pattern arrives", async () => {
    const source = new URL("./optional-draft.fixture.tsx", import.meta.url);
    await exerciseInstance(source, async (page, _key, update) => {
      const draft = page.locator("cf-input input");
      await draft.waitFor();
      await draft.pressSequentially("Milk");
      const shown = page.locator('span:text-is("Milk")');
      await shown.waitFor();
      await update((text) =>
        text.replace("<section>", '<section title="Next">')
      );
      await page.locator('section[title="Next"]').waitFor();
      await shown.waitFor();
      expect(await draft.inputValue()).toBe("Milk");
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.locator('p:text-is("Milk")').waitFor();
      expect(await draft.inputValue()).toBe("");
    });
  });

  it("shows a page that reached a limit again without a reload", async () => {
    await exerciseInstance(
      new URL("./large-page.fixture.tsx", import.meta.url),
      async (page, _key, _update, call, disconnects) => {
        await page.locator('p:text-is("size 3")').waitFor();
        const initial = disconnects();
        const limit = page.getByText("because it reached the limit");
        for (let round = 0; round < 2; round++) {
          await call("grow");
          await limit.waitFor();
          expect(await page.getByText("size").count()).toBe(0);
          await call("shrink");
          await page.locator('p:text-is("size 4")').waitFor();
          expect(await limit.count()).toBe(0);
        }
        expect(disconnects()).toBe(initial);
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
              const message = decodeServerMessage(browserFrame(data));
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
  it("waits while the server is unavailable, when it opens and when it returns (T-CONN-5)", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page) => {
        const draft = page.locator("cf-input input");
        await draft.waitFor();
        const sockets: WebSocketRoute[] = [];
        let refusals = Infinity;
        let refused = 0;
        await page.routeWebSocket(/\/ws$/, (route) => {
          if (!refusals) {
            route.connectToServer();
            sockets.push(route);
            return;
          }
          refusals--;
          refused++;
          route.send(Buffer.from(encodeControl({
            kind: "refused",
            reason: "unavailable",
            features: [],
            retryAfterMs: 300,
          })));
          route.close();
        });
        await page.reload();
        const interrupted = page.getByText("Connection interrupted.");
        await page.getByText("cannot open your Home").waitFor();
        refusals = 1;
        await draft.waitFor();
        expect(refused).toBeGreaterThanOrEqual(2);
        expect(await interrupted.count()).toBe(0);

        await draft.pressSequentially("Milk");
        const shown = page.locator('span:text-is("Milk")');
        await shown.waitFor();
        await shown.evaluate((span) => span.dataset.drawn = "once");
        const before = refused;
        refusals = Infinity;
        for (const socket of sockets.splice(0)) socket.close();
        await interrupted.waitFor();
        await page.getByRole("button", { name: "Save draft" }).click();
        refusals = 1;
        await page.locator('p:text-is("Milk")').waitFor();
        expect(refused).toBeGreaterThan(before);
        expect(await page.locator("span[data-drawn=once]").count()).toBe(1);
      },
    );
  });
  it("keeps the page's connection while a second sign-in waits for the server (T-CONN-5)", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page, key) => {
        const draft = page.locator("cf-input input");
        await draft.waitFor();
        const refuse = refuseSessions(page);
        await refuse.ready;
        await page.reload();
        await draft.waitFor();
        refuse.next(Infinity);
        await page.evaluate(() => {
          location.hash = "k=malformed";
        });
        const loaded = page.waitForEvent("load");
        await page.getByLabel("Identity key file").setInputFiles(key);
        await page.getByText(
          "The server is busy or cannot open your Home. Trying again…",
        ).waitFor();
        refuse.next(1);
        await loaded;
        expect(refuse.refused).toBeGreaterThanOrEqual(2);
        // Only the reload after the sign-in ends the page's connection.
        expect(refuse.lostBeforeOpening).toBe(0);
        await draft.waitFor();
      },
    );
  });
  it("creates one persona when each of its sessions is refused once (T-CONN-5)", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page, key) => {
        const draft = page.locator("cf-input input");
        await draft.waitFor();
        const refuse = refuseSessions(page);
        await refuse.ready;
        await page.reload();
        await draft.waitFor();
        page.on("dialog", (dialog) => dialog.accept("Work"));
        await page.getByRole("button", { name: "My Spaces" }).click();
        refuse.next(Infinity);
        await page.getByRole("button", { name: "New persona profile" }).click();
        // The person sees why nothing else happens.
        await page.getByText(
          "The server is busy or cannot open your Home. Trying again…",
        ).waitFor();
        refuse.alternate();
        await page.getByLabel("Identity key file").setInputFiles(key);
        const loaded = page.waitForEvent("load");
        await page.getByRole("button", { name: "Confirm" }).click();
        await loaded;
        await page.getByText("No profile yet.").waitFor();
        expect(refuse.refused).toBeGreaterThanOrEqual(4);
        // The persona has one Home and one profile.
        expect(refuse.created).toBe(2);

        // The page first asks the person's own Home for the persona.
        const before = refuse.refused;
        refuse.next(Infinity);
        await page.reload();
        await page.getByText("Connection interrupted.").waitFor();
        refuse.next(1);
        await page.getByText("No profile yet.").waitFor();
        expect(refuse.refused).toBeGreaterThanOrEqual(before + 2);
      },
      false,
      [],
      5,
    );
  });
  it("does not offer to give up a persona's changes for a message of another session", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page, key) => {
        await page.locator("cf-input input").waitFor();
        // While `held`, the page gets no answer to what it sends.
        let held = false;
        const sent = Promise.withResolvers<void>();
        const listing = Promise.withResolvers<void>();
        // Counts the sessions of the last load only.
        let counted = false;
        let sessions = 0;
        await page.routeWebSocket(/\/ws$/, (route) => {
          const counts = counted;
          const server = route.connectToServer();
          let third: number | undefined;
          route.onMessage((message) => {
            const bytes = new Uint8Array(message as Buffer);
            if (held && bytes[5] === 41) sent.resolve();
            if (
              third !== undefined && hasRoute(bytes[5]) &&
              routeFrame(bytes).session === third
            ) {
              const session = third;
              listing.resolve();
              // The server cannot read this request.
              sent.promise.then(() =>
                route.send(Buffer.from(encodeControl({
                  kind: "closing",
                  reason: "protocol",
                  session,
                })))
              );
              return;
            }
            server.send(message);
          });
          server.onMessage((message) => {
            const bytes = browserFrame(message as Buffer);
            if (hasRoute(bytes[5])) {
              if (held) return;
            } else {
              const control = decodeControl(bytes);
              if (
                counts && control.kind === "welcome" && ++sessions === 3
              ) {
                third = control.session;
              }
            }
            route.send(message);
          });
        });
        await page.reload();
        await page.locator("cf-input input").waitFor();
        page.on("dialog", (dialog) => dialog.accept("Work"));
        await page.getByRole("button", { name: "My Spaces" }).click();
        await page.getByRole("button", { name: "New persona profile" }).click();
        await page.getByLabel("Identity key file").setInputFiles(key);
        const loaded = page.waitForEvent("load");
        await page.getByRole("button", { name: "Confirm" }).click();
        await loaded;
        await page.getByText("No profile yet.").waitFor();

        // The page opens a session of the person to find the persona, then the
        // persona's own, and then one of the person to list the personas.
        const url = page.url();
        await page.goto("about:blank");
        counted = true;
        await page.goto(url);
        await page.getByText("No profile yet.").waitFor();
        await listing.promise;
        held = true;
        await page.getByRole("textbox", { name: "Profile name" })
          .pressSequentially("Ada");
        await page.getByRole("button", { name: "Save name" }).click();
        await page.getByText("Session ended (protocol).").waitFor();
        await page.getByRole("button", { name: "Reconnect", exact: true })
          .waitFor();
        expect(
          await page.getByText("Reconnect without these changes").count(),
        ).toBe(0);
      },
      false,
      [],
      5,
    );
  });
  it("stops waiting to create a persona when the page's session ends (T-CONN-5)", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page) => {
        const draft = page.locator("cf-input input");
        await draft.waitFor();
        const refuse = refuseSessions(page);
        await refuse.ready;
        await page.clock.install();
        await page.reload();
        await draft.waitFor();
        page.on("dialog", (dialog) => dialog.accept("Work"));
        await page.getByRole("button", { name: "My Spaces" }).click();
        refuse.next(Infinity);
        await page.getByRole("button", { name: "New persona profile" }).click();
        await page.getByText(
          "The server is busy or cannot open your Home. Trying again…",
        ).waitFor();
        // Each attempt reads the server's address first.
        const address = "/.well-known/cf-server";
        const attempt = page.waitForRequest((r) => r.url().includes(address));
        await page.clock.runFor(20_000);
        await attempt;
        refuse.end();
        await page.getByText("Session ended (authority).").waitFor();
        let attempts = 0;
        page.on("request", (request) => {
          if (request.url().includes(address)) attempts++;
        });
        await page.clock.runFor(60_000);
        expect(attempts).toBe(0);
      },
      false,
      [],
      5,
    );
  });

  describe("a person who leaves a note", () => {
    const note = new URL(
      "../../../patterns/system/notes/note.tsx",
      import.meta.url,
    );
    const open = (page: Page) =>
      page.locator("cf-code-editor[data-version] textarea:not([readonly])");
    const text = "Milk and honey";

    /** Waits until the page shows the text, saved. */
    const saved = (page: Page) =>
      page.locator("cf-code-editor").evaluate(
        async (editor: HTMLElement, text) => {
          const end = performance.now() + 30_000;
          while (true) {
            const value = editor.shadowRoot?.querySelector("textarea")?.value;
            const { pending } = editor.dataset;
            if (value === text && pending === "false") return;
            if (performance.now() > end) {
              const state = JSON.stringify({ value, pending });
              throw new Error(`The editor has to show "${text}", has ${state}`);
            }
            await new Promise((resolve) => setTimeout(resolve, 20));
          }
        },
        text,
      );

    /** Records each question whether to leave the page, and agrees. */
    const questions = (page: Page) => {
      const asked: string[] = [];
      page.on("dialog", async (dialog) => {
        asked.push(dialog.type());
        await dialog.accept();
      });
      return asked;
    };

    it("finds all letters that they typed just before on a slow connection", async () => {
      await exerciseInstance(note, async (page) => {
        await open(page).waitFor();
        const asked = questions(page);
        // A second letter waits this long for the answer to the first.
        await page.routeWebSocket(/\/ws$/, (socket) => {
          const server = socket.connectToServer();
          server.onMessage((message) => {
            setTimeout(() => socket.send(message), 300);
          });
        });
        await page.reload();
        await open(page).pressSequentially(text);
        const address = page.url();
        await page.getByRole("link", { name: "Members" }).click();
        await page.waitForURL((url) => url.href !== address);
        expect(asked).toEqual([]);
        // The page waited for the server, and left nothing for the next one.
        expect(
          await page.evaluate(() => sessionStorage.getItem("cf.row.unsaved.1")),
        ).toBe(null);
        await page.goto(address);
        await saved(page);
      }, true);
    });

    it("stays on the page when a text was not saved, and shows it", async () => {
      await exerciseInstance(note, async (page) => {
        await open(page).waitFor();
        const asked = questions(page);
        let refuse: (() => void) | undefined;
        await page.routeWebSocket(/\/ws$/, (socket) => {
          const server = socket.connectToServer();
          /** The number of the last message in each session. */
          const last = new Map<number, bigint>();
          server.onMessage((message) => {
            socket.send(message);
            if (typeof message === "string") return;
            const bytes = browserFrame(message);
            if (!numbered.includes(bytes[5]!)) return;
            const seq = new DataView(bytes.buffer).getBigUint64(10, true);
            last.set(routeFrame(bytes).session, seq);
          });
          socket.onMessage((message) => {
            const edit = typeof message !== "string" &&
              editIn(new Uint8Array(message));
            if (!edit) return server.send(message);
            // The edit gets lost, and then the person may not see the text.
            const { subId, view, hole, at, session } = edit;
            refuse = () =>
              socket.send(Buffer.from(encodeMessage({
                kind: "editors",
                ...(session && { session }),
                seq: last.get(session)! + 1n,
                updates: [{
                  editors: [{ subId, view, hole, at: at! }],
                  update: { kind: "editorClosed", reason: "withheld" },
                }],
              })));
          });
        });
        await page.reload();
        await open(page).pressSequentially(text);
        const address = page.url();
        const members = page.getByRole("link", { name: "Members" });
        await members.click();
        await page.getByText("Saving what you typed").waitFor();
        refuse!();
        await page.getByText("Some of what you typed was not saved.").waitFor();
        expect(page.url()).toBe(address);
        // The route sends the closure directly to the editor. The server's
        // socket sees no closure, and the editor shows the reason exactly once.
        const editor = page.locator("cf-code-editor");
        const reason = editor.getByText("This text is not shown to you");
        expect(await reason.count()).toBe(1);
        const report = editor.getByText(text);
        expect(await report.count()).toBe(1);
        await members.click();
        await page.waitForURL((url) => url.href !== address);
        expect(asked).toEqual([]);
      }, true);
    });

    it("goes at once when they press again, and finds all letters", async () => {
      await exerciseInstance(note, async (page) => {
        await open(page).waitFor();
        const asked = questions(page);
        const sockets = new Set<WebSocketRoute>();
        await page.routeWebSocket(/\/ws$/, (socket) => {
          sockets.add(socket);
          const server = socket.connectToServer();
          server.onMessage((message) => {
            if (sockets.has(socket)) socket.send(message);
          });
        });
        // Without this timer, only the second press ends the wait.
        await page.addInitScript(() => {
          const { setTimeout } = globalThis;
          const timer = (run: () => void, ms?: number, ...rest: []) =>
            ms === 5_000 ? 0 : setTimeout(run, ms, ...rest);
          Object.assign(globalThis, { setTimeout: timer });
        });
        await page.reload();
        await open(page).waitFor();
        // The server stores the first letter, and the page never learns it.
        sockets.clear();
        await open(page).pressSequentially(text);
        const address = page.url();
        const members = page.getByRole("link", { name: "Members" });
        await members.click();
        await page.getByText("Saving what you typed").waitFor();
        expect(page.url()).toBe(address);
        await members.click();
        await page.waitForURL((url) => url.href !== address);
        expect(asked).toEqual([]);
        await page.goto(address);
        await saved(page);
        await page.reload();
        await saved(page);
      }, true);
    });

    it("finds all letters that they typed without a connection", async () => {
      await exerciseInstance(note, async (page) => {
        await open(page).waitFor();
        const asked = questions(page);
        const sockets: WebSocketRoute[] = [];
        let online = Promise.resolve();
        await page.routeWebSocket(/\/ws$/, async (route) => {
          await online;
          route.connectToServer();
          sockets.push(route);
        });
        await page.reload();
        await open(page).waitFor();
        const back = Promise.withResolvers<void>();
        online = back.promise;
        await Promise.all(sockets.map((socket) => socket.close()));
        await page.getByText("Connection interrupted.").waitFor();
        await open(page).pressSequentially(text);
        const address = page.url();
        await page.getByRole("link", { name: "Members" }).click();
        await page.waitForURL((url) => url.href !== address);
        expect(asked).toEqual([]);
        back.resolve();
        await page.goto(address);
        await saved(page);
        // The text is stored, and stored once.
        await page.reload();
        await saved(page);
      }, true);
    });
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
  it("shows its own message and navigation over a view that tries to cover them", async () => {
    await exerciseInstance(
      new URL("./covering-view.fixture.tsx", import.meta.url),
      async (page) => {
        await page.getByRole("button", { name: "grant…" }).press("Enter");
        const messages = page.locator(".row-messages");
        const message = messages.getByRole("alert").locator("p");
        await message.waitFor();
        const isOnTop = (own: ReturnType<Page["locator"]>) =>
          own.evaluate((element) => {
            const { x, y, width, height } = element.getBoundingClientRect();
            const top = document.elementFromPoint(
              x + width / 2,
              y + height / 2,
            );
            return element.contains(top);
          });
        const nav = page.locator("nav a").first();
        const inSight = async (shown: ReturnType<Page["locator"]>) => {
          for (const own of [shown, nav]) expect(await isOnTop(own)).toBe(true);
        };
        await inSight(message);
        expect(await page.evaluate(() => scrollY)).toBe(0);
        const scrolled = await page.evaluate(() => {
          document.querySelector<HTMLElement>(".row-shell > main")!.style
            .minHeight = "3000px";
          scrollTo(0, 1000);
          return scrollY;
        });
        expect(scrolled).toBe(1000);
        await inSight(message);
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
        await page.getByRole("button", { name: "cover" }).press("Enter");
        const refusal = page.getByRole("alert");
        await refusal.waitFor();
        expect(await refusal.innerText()).toBe("The pattern says: Not today");
        await inSight(refusal);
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

describe("row-shell-browser: going back", { ignore: unavailable }, () => {
  const draftPage = new URL("./optional-draft.fixture.tsx", import.meta.url);

  /** Types a draft, and marks the element that shows it. */
  async function drawDraft(page: Page) {
    const draft = page.locator("cf-input input");
    await draft.waitFor();
    await draft.pressSequentially("Milk");
    const shown = page.locator('span:text-is("Milk")');
    await shown.waitFor();
    await settled(page);
    await shown.evaluate((span) => span.dataset.drawn = "once");
    return page.locator("span[data-drawn=once]");
  }

  /** Waits until the view has the server's answer to everything typed. */
  const settled = (page: Page) =>
    page.evaluate(() =>
      (globalThis as typeof globalThis & {
        commonfabric: { viewSettled(): Promise<void> };
      }).commonfabric.viewSettled()
    );

  /** Opens another page of the space, as a person does. */
  async function leave(page: Page) {
    await page.getByRole("link", { name: "Members" }).click();
    await page.locator("cf-input input").waitFor({ state: "detached" });
  }

  /** Goes back, and waits until the page is visible. */
  async function goBack(page: Page) {
    await page.evaluate(() => history.back()).catch(() => {
      // The page that asked is gone.
    });
    await page.locator("cf-input input").waitFor();
  }

  it("shows the page as the person left it, and takes the next press", async () => {
    await exerciseInstance(draftPage, async (page) => {
      const kept = await drawDraft(page);
      await leave(page);
      await goBack(page);
      expect(await kept.textContent()).toBe("Milk");
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.locator('p:text-is("Milk")').waitFor();
      expect(await kept.count()).toBe(1);

      // It can be left and opened again any number of times.
      await leave(page);
      await goBack(page);
      await page.locator("cf-input input").pressSequentially("Bread");
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.locator('p:text-is("Bread")').waitFor();
      expect(await kept.count()).toBe(1);
    });
  });

  it("shows what has changed while the person was away", async () => {
    await exerciseInstance(draftPage, async (page, _key, update) => {
      await drawDraft(page);
      await page.evaluate(() => document.documentElement.dataset.kept = "yes");
      await leave(page);
      await update((text) =>
        text.replace("<section>", '<section title="Next">')
      );
      await goBack(page);
      await page.locator('section[title="Next"]').waitFor();
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.locator('p:text-is("Milk")').waitFor();
      expect(await page.locator("html[data-kept]").count()).toBe(1);
    });
  });

  it("loads the page again when a press waited as the person left", async () => {
    await exerciseInstance(draftPage, async (page) => {
      let online = Promise.resolve();
      const sockets: WebSocketRoute[] = [];
      await page.locator("cf-input input").waitFor();
      await page.routeWebSocket(/\/ws$/, async (route) => {
        await online;
        route.connectToServer();
        sockets.push(route);
      });
      await page.reload();
      const kept = await drawDraft(page);
      const back = Promise.withResolvers<void>();
      online = back.promise;
      await Promise.all(sockets.splice(0).map((socket) => socket.close()));
      await page.getByText("Connection interrupted.").waitFor();
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.goto(new URL("/build-manifest.json", page.url()).href);
      back.resolve();
      await goBack(page);
      await kept.waitFor({ state: "detached" });
      await page.locator("cf-input input").pressSequentially("Bread");
      await page.getByRole("button", { name: "Save draft" }).click();
      await page.locator('p:text-is("Bread")').waitFor();
    });
  });

  it("loads a page again whose history was open", async () => {
    await exerciseInstance(draftPage, async (page) => {
      const history = page.getByRole("link", { name: "History" });
      const back = page.getByRole("button", { name: "Step back" });
      const kept = await drawDraft(page);
      await history.click();
      await back.waitFor();
      await history.click();
      await back.waitFor({ state: "hidden" });
      await leave(page);
      await goBack(page);
      await kept.waitFor({ state: "detached" });
      await history.click();
      await back.click();
      await page.locator('fieldset[aria-busy="false"]').getByText(/Preview #/)
        .waitFor();
    });
  });

  it("shows nothing of the page once the browser is signed in as nobody", async () => {
    await exerciseInstance(draftPage, async (page) => {
      const kept = await drawDraft(page);
      await leave(page);
      await page.evaluate(async () => {
        const open = indexedDB.open("cf.row");
        await new Promise((done) => open.onsuccess = done);
        const tx = open.result.transaction("records", "readwrite");
        for (const version of [1, 2]) {
          tx.objectStore("records").delete("cf.row.device.v" + version);
        }
        await new Promise((done) => tx.oncomplete = done);
        open.result.close();
      });
      await page.evaluate(() => history.back()).catch(() => {});
      await page.getByLabel("Identity key file").waitFor();
      expect(await kept.count()).toBe(0);
      expect(await page.getByText("Milk").count()).toBe(0);
    });
  });
});
