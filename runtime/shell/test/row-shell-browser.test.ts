/** Drives the compiled row shell and its Wasm core in a fresh Chrome profile. */

import { readBrowserDevice } from "./row-device.fixture.ts";
import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";
import { dirname, join } from "@std/path";

import { didFromDigest } from "@commonfabric/lib-shell/row";

import {
  type Bytes,
  decodeServerMessage,
  decodeTextEdit,
  encodeMessage,
  FrameReader,
  textHandler,
} from "@commonfabric/client/protocol";
import { describe, it } from "@commonfabric/test-support/test";

import {
  chrome,
  type Page,
  type WebSocketRoute,
} from "../../client/integration/browser.ts";
import { createSpace } from "../../client/integration/directory.ts";
import { RowDriver } from "../../client/src/driver/mod.ts";
import { routeFrame } from "../../client/src/protocol/codec.ts";
import { decodeSigned } from "../../client/src/trusted/interaction.ts";
import { commitGesture } from "../../client/scripts/browser-transfers.ts";
import { decodeDelegation, SigningKey } from "../../client/src/identity/mod.ts";
import { rowLocation } from "../src/row/mod.ts";
import {
  installBuild,
  invite,
  saveInstance,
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
        const instance = await saveInstance(driver, source, imports);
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

/** Returns the edit of a shared text in a message of the page, if it has one. */
function editIn(bytes: Bytes) {
  // The page signs its events, which no other kind of message has.
  if (bytes[5] !== 41) return;
  const event = decodeSigned(bytes);
  if (event.kind !== "event" || event.target.handler !== textHandler) return;
  return { ...decodeTextEdit(event.arguments), session: event.sessionSlot };
}

/** The kinds of the server's messages that start with their number. */
const numbered = [4, 5, 6, 7, 10, 11, 21, 23, 25, 27, 29, 34, 36];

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
            const bytes = new Uint8Array(message);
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
                kind: "editorClosed",
                ...(session && { session }),
                seq: last.get(session)! + 1n,
                subId,
                view,
                hole,
                at,
                reason: "withheld",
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
        const report = page.locator("cf-code-editor").getByText(text);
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
