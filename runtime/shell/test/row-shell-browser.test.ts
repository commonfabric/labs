/** Drives the compiled row shell and its Wasm core in a fresh Chrome profile. */

import { readBrowserDevice } from "./row-device.fixture.ts";
import { expect } from "@std/expect";
import { existsSync } from "@std/fs/exists";
import { dirname, join } from "@std/path";

import { didFromDigest } from "@commonfabric/lib-shell/row";

import {
  decodeServerMessage,
  encodeControl,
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
import { commitGesture } from "../../client/scripts/browser-transfers.ts";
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

/** Saves source with its imported siblings and opens a new instance in a fresh space or beside the installed root. */
async function exerciseInstance(
  source: URL,
  visit: (page: Page, key: string) => Promise<void>,
  standalone = false,
  imports: readonly string[] = [],
  otherQuota?: number,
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
          await visit(page, key);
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
    otherQuota,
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
  it("waits while the server is unavailable, when it opens and when it returns (T-CONN-5)", async () => {
    await exerciseInstance(
      new URL("./optional-draft.fixture.tsx", import.meta.url),
      async (page) => {
        const draft = page.locator("cf-input input");
        await draft.waitFor();
        const sockets: WebSocketRoute[] = [];
        let refusals = 2;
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
        const busy = page.getByText("The server is busy. Trying again…");
        await busy.waitFor();
        await draft.waitFor();
        expect(refused).toBe(2);
        expect(await busy.count()).toBe(0);

        await draft.pressSequentially("Milk");
        const shown = page.locator('span:text-is("Milk")');
        await shown.waitFor();
        await shown.evaluate((span) => span.dataset.drawn = "once");
        refusals = 2;
        for (const socket of sockets.splice(0)) socket.close();
        await page.getByText("Connection interrupted.").waitFor();
        await page.getByRole("button", { name: "Save draft" }).click();
        await page.locator('p:text-is("Milk")').waitFor();
        expect(refused).toBe(4);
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
        refuse.next(2);
        await page.evaluate(() => {
          location.hash = "k=malformed";
        });
        const loaded = page.waitForEvent("load");
        await page.getByLabel("Identity key file").setInputFiles(key);
        await page.getByText("The server is busy. Trying again…").waitFor();
        await loaded;
        expect(refuse.refused).toBe(2);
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
        await page.getByText("The server is busy. Trying again…").waitFor();
        refuse.alternate();
        await page.getByLabel("Identity key file").setInputFiles(key);
        const loaded = page.waitForEvent("load");
        await page.getByRole("button", { name: "Confirm" }).click();
        await loaded;
        await page.getByText("No profile yet.").waitFor();
        expect(refuse.refused).toBeGreaterThanOrEqual(4);
        // The persona has one Home and one profile.
        expect(refuse.created).toBe(2);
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
        await page.getByText("The server is busy. Trying again…").waitFor();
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
