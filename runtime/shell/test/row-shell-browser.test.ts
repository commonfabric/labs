/** Drives the compiled row shell and its Wasm core in a fresh Chrome profile. */

import { readBrowserDevice } from "./row-device.fixture.ts";
import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";
import { dirname, join } from "@std/path";

import { didFromDigest } from "@commonfabric/lib-shell/row";

import {
  type Control,
  decodeClientMessage,
  decodeServerMessage,
  encodeControl,
  encodeMessage,
  FrameReader,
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
import { decodeDelegation, SigningKey } from "../../client/src/identity/mod.ts";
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
          await page.getByText(/^(Joined|Invitation unavailable)$/).waitFor();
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
          expect(new SigningKey(Uint8Array.fromHex(device.deviceSeed)).did)
            .toBe(delegation.delegate);
          expect(Object.keys(saved.local)).toEqual([]);
          expect(saved.session).toEqual({});
          expect(saved.databases.map((d) => d.name)).toContain("cf.row");
          expect(device).toEqual({
            principal,
            deviceSeed: device.deviceSeed,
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

/** Saves source with its imported siblings and opens a new instance in a fresh space or beside the installed root. */
async function exerciseInstance(
  source: URL,
  visit: (page: Page) => Promise<void>,
  standalone = false,
  imports: readonly string[] = [],
) {
  const seed = crypto.getRandomValues(new Uint8Array(32));
  const owner = new SigningKey(seed);
  await withDirectory(
    owner,
    owner.did,
    async ({ url, identity, space: installed }, _, dir) => {
      const space = standalone
        ? (await createSpace(url, identity, owner)).space
        : installed;
      const key = join(dirname(dir), "owner.key");
      await Deno.writeFile(key, seed, { mode: 0o600 });
      const driver = await RowDriver.connectDirectory(
        url,
        owner,
        identity,
        space,
      );
      try {
        const entry = "main.tsx";
        const { result } = await driver.save(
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
          result.kind !== "accepted" || result.outcome.kind !== "committed"
        ) throw new Error("Save failed");
        const { lineage } = JSON.parse(new TextDecoder().decode(result.lock));
        const instance = await instantiate(driver, lineage, false);
        const base = new URL(url);
        const did = didFromDigest(Uint8Array.fromHex(space));
        const route = rowLocation(base, {
          address: `cf://${base.host}/${did}/cfrow1:${instance}`,
          embed: false,
        });
        await chrome(async (page) => {
          const closed: number[] = [];
          let admitted = false;
          page.on("websocket", (socket) => {
            socket.on("framereceived", ({ payload }) => {
              if (typeof payload === "string") return;
              const message = decodeServerMessage(new Uint8Array(payload));
              if (message.kind === "presence" && message.admitted) {
                admitted = true;
              }
              if (message.kind === "editorClosed") closed.push(message.subId);
            });
          });
          await page.goto(route.href);
          await page.getByLabel("Identity key file").setInputFiles(key);
          await visit(page);
          expect(closed).toEqual([]);
          if (await page.locator("cf-code-editor").count()) {
            expect(admitted).toBe(true);
          }
        });
      } finally {
        await driver.close();
      }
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

/** Waits until the server has answered every action made on the page. */
function settled(page: Page) {
  return page.evaluate(() =>
    (globalThis as typeof globalThis & {
      commonfabric: { viewSettled(): Promise<void> };
    }).commonfabric.viewSettled()
  );
}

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
          // The server still refuses this client.
          await page.getByRole("button", { name: "Reconnect" }).click();
          await page.getByText("Session ended (authentication).").waitFor();
          blocked = false;
          await page.getByRole("button", { name: "Reconnect" }).click();
          const item = page.locator('p:text-is("Milk")');
          await item.waitFor();
          expect(await item.count()).toBe(1);
          const [id] = events;
          expect(events).toEqual(received ? [id] : [id, id]);
          await page.reload();
          await item.waitFor();
          expect(await item.count()).toBe(1);
        },
      );
    });
  }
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
          expect(await page.getByText("1 change is kept in this tab").count())
            .toBe(stored ? 1 : 0);
          await page.getByRole("button", { name: "Reconnect" }).click();
          const milk = page.locator('p:text-is("Milk")');
          await input.waitFor();
          if (stored) await milk.waitFor();
          expect(await milk.count()).toBe(stored ? 1 : 0);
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
            const kept = page.getByText("kept in this tab");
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
