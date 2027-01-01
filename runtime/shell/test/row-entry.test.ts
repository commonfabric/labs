/** Boots the production HTML in Chrome against a signed native directory. */

import { readBrowserDevice } from "./row-device.fixture.ts";
import { expect } from "@std/expect";
import { dirname } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import {
  decodeClientMessage,
  decodeServerMessage,
  encodeControl,
  type EndSession,
  spaceVerbs,
} from "@commonfabric/client/protocol";
import {
  didFromDigest,
  RowDriver,
  spaceDigest,
} from "@commonfabric/lib-shell/row";
import { withStuckNet } from "@commonfabric/test-support/stuck-net";
import { describe, it } from "@commonfabric/test-support/test";

import { browserFrame } from "../../client/scripts/browser-transfers.ts";
import {
  chrome,
  type Page,
  run,
  webkit,
} from "../../client/integration/browser.ts";
import { playwrightInstalled } from "../../client/integration/playwright.ts";
import { assetPath } from "../../client/src/boot/manifest.ts";
import {
  decodeDelegation,
  didFromPublicKey,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import { decodeSigned } from "../../client/src/trusted/interaction.ts";
import { rowLocation } from "../src/row/location.ts";
import { openDirectory } from "../src/row/membership.ts";
import {
  installBuild,
  invite,
  publishFiles,
  withDirectory,
} from "./row-shell-directory.ts";

const encode = (s: string) => new TextEncoder().encode(s);

/** The replacement marker is served only as part of the verified build. */
async function replacement(dir: string) {
  return publishFiles(dir, {
    "index.html": await Deno.readFile(dir + "/index.html"),
    "main.js": encode('document.body.textContent = "Replacement running";'),
    "worker.js": encode("postMessage(1)"),
    "commonfabric_core_wasm.wasm": Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0),
  });
}

/** Serves the browser module and production bootstrap at the test routes. */
async function install(dir: string) {
  const source = await run(Deno.execPath(), [
    "bundle",
    "--platform",
    "browser",
    "runtime/shell/src/row/start.ts",
  ]);
  const html = await Deno.readTextFile(
    new URL("../public/index.html", import.meta.url),
  );
  const js = encode(source);
  const page = encode(
    html.replace(
      'src="/scripts/bootstrap.js"',
      'data-worker="" data-wasm="" src="' +
        assetPath("main.js", sha256(js).toHex()) + '"',
    ),
  );
  await Deno.mkdir(dir, { recursive: true });
  await Deno.writeFile(dir + "/index.html", page);
  return publishFiles(dir, {
    "index.html": page,
    "main.js": js,
    "worker.js": encode("postMessage(1)"),
    "commonfabric_core_wasm.wasm": Uint8Array.of(0, 97, 115, 109, 1, 0, 0, 0),
  });
}

/** Serves a page that names its worker and core, as the packaged page does. */
function nameAssets(
  page: Page,
  url: string,
  { files }: Awaited<ReturnType<typeof install>>,
) {
  const asset = (name: string) =>
    files.find((file) => file.name === name)!.path;
  return page.route(url + "/", (route) =>
    route.fulfill({
      contentType: "text/html",
      body: `<!doctype html>
      <script type="module" src="${asset("main.js")}"
        data-worker="${asset("worker.js")}"
        data-wasm="${asset("commonfabric_core_wasm.wasm")}"></script>`,
    }));
}

/**
 * Adds markup to the shell's page as an injection would, and returns the
 * marks of the scripts that ran and the directives that refused the others.
 */
async function inject(page: Page, url: string, keep: boolean) {
  const foreign = "https://foreign.test";
  const requests: string[] = [];
  await page.route(foreign + "/**", (route) => {
    requests.push(route.request().url());
    return route.fulfill({
      contentType: "text/javascript",
      body: "ran.push('foreign')",
    });
  });
  await page.addInitScript(() => {
    const ran: string[] = [];
    const refused: string[] = [];
    Object.assign(globalThis, { ran, refused });
    document.addEventListener("securitypolicyviolation", (event) => {
      refused.push(event.effectiveDirective);
    });
  });
  await page.route(url + "/", async (route) => {
    const response = await route.fetch();
    const headers = response.headers();
    if (!keep) delete headers["content-security-policy"];
    await route.fulfill({
      status: response.status(),
      headers,
      body: (await response.text()).replace(
        "<body>",
        `<body><script>ran.push("inline")</script>
        <script src="${foreign}/foreign.js"></script>
        <script src="data:text/javascript,ran.push('data')"></script>
        <img src="data:," onerror="ran.push('handler')">
        <img src="${foreign}/face.png"><video src="${foreign}/clip.mp4"></video>`,
      ),
    });
  });
  await page.goto(url + "/");
  await page.getByLabel("Identity key file").waitFor({ state: "attached" });
  // The shell's own origin can make these locations at run time.
  await page.evaluate(async (foreign) => {
    const locations = [
      URL.createObjectURL(new Blob(["ran.push('blob')"])),
      undefined,
    ];
    for (const src of locations) {
      const script = document.createElement("script");
      const done = new Promise((resolve) => {
        script.onload = script.onerror = resolve;
      });
      if (src) script.src = src;
      else script.textContent = "ran.push('element')";
      document.body.append(script);
      if (src) await done;
    }
    const base = document.createElement("base");
    base.href = foreign + "/";
    document.head.prepend(base);
  }, foreign);
  const result = await page.evaluate(() => ({
    ran: Reflect.get(globalThis, "ran") as string[],
    refused: Reflect.get(globalThis, "refused") as string[],
    base: new URL(document.baseURI).origin,
  }));
  return { ...result, requests };
}

/** Drops the first successful redemption receipt before Home can record the join. */
async function loseRedemptionReceipt(page: Page, space: string) {
  const committed = Promise.withResolvers<void>();
  const calls = { previews: 0, redemptions: 0 };
  await page.routeWebSocket("**/*", (socket) => {
    const upstream = socket.connectToServer();
    let redeem: string | undefined;
    socket.onMessage((payload) => {
      if (typeof payload !== "string" && payload[5] === 0) {
        const read = decodeClientMessage(new Uint8Array(payload));
        if (
          read.kind === "subscribe" && read.space === space &&
          read.view === 5
        ) calls.previews++;
      }
      if (typeof payload !== "string" && payload[5] === 41) {
        const event = decodeSigned(new Uint8Array(payload));
        if (
          event.kind === "event" &&
          spaceDigest(didFromPublicKey(event.spaceId)) === space &&
          event.target.handler === spaceVerbs.redeem
        ) {
          calls.redemptions++;
          if (calls.redemptions === 1) redeem = event.clientEventId.toHex();
        }
      }
      upstream.send(payload);
    });
    upstream.onMessage((payload) => {
      if (redeem && typeof payload !== "string") {
        const frame = decodeServerMessage(browserFrame(payload));
        if (
          frame.kind === "frame" &&
          frame.outcomes.some((outcome) =>
            outcome.clientEventId === redeem &&
            outcome.kind === "committed"
          )
        ) {
          committed.resolve();
          return;
        }
      }
      socket.send(payload);
    });
  });
  return { calls, committed: committed.promise };
}

describe("Shipped row shell", () => {
  for (
    const [name, launch] of Object.entries({ Chrome: chrome, WebKit: webkit })
  ) {
    it("T-CLIENT-37 refuses scripts injected into its page in " + name, {
      ignore: launch === webkit && !playwrightInstalled("webkit"),
    }, async () => {
      const owner = new SigningKey();
      await withDirectory(owner, owner.did, async ({ url }) => {
        await launch(async (page) => {
          const { refused, ...injected } = await inject(page, url, true);
          expect(injected).toEqual({ ran: [], base: url, requests: [] });
          expect(new Set(refused)).toEqual(
            new Set([
              "script-src-elem",
              "script-src-attr",
              "base-uri",
              "img-src",
              "media-src",
            ]),
          );
        });
        // The same markup runs on a page with no policy.
        await launch(async (page) => {
          const { ran, base } = await inject(page, url, false);
          expect(ran.sort()).toEqual([
            "blob",
            "data",
            "element",
            "foreign",
            "handler",
            "inline",
          ]);
          expect(base).toBe("https://foreign.test");
        });
      }, install);
    });
  }

  it("resumes a join without an instance after a single-use redemption commits", async () => {
    const owner = new SigningKey();
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const guest = new SigningKey(seed);
    await withDirectory(owner, guest.did, async (server, _, dir) => {
      const link = await invite(server, owner);
      link.searchParams.delete("instance");
      const address = link.searchParams.get("address")!.replace(
        /~space$/,
        "~root",
      );
      const path = dirname(dir) + "/guest.key";
      await Deno.writeFile(path, seed, { mode: 0o600 });
      await chrome(async (page) => {
        const { calls, committed } = await loseRedemptionReceipt(
          page,
          server.space,
        );
        const join = page.getByRole("button", { name: "Join", exact: true });
        await page.goto(link.href);
        await join.click();
        await page.getByLabel("Identity key file").setInputFiles(path);
        await withStuckNet(committed, "First redemption committed");
        await page.goto("about:blank");
        const driver = await RowDriver.connectDirectory(
          server.url,
          guest,
          server.identity,
          spaceDigest(guest.did),
        );
        try {
          const root = await driver.resolve(
            "cf://" + link.host + "/" + guest.did + "/~root",
          );
          if (root.kind !== "found") throw new Error("Missing Home");
          const home = await openDirectory(driver, guest.did, root.entity);
          expect(await home.pending()).toMatchObject([{
            kind: "join",
            instance: server.instance,
          }]);
          expect(await home.spaces()).toEqual([]);
          await page.goto(link.href);
          await join.click();
          const destination = rowLocation(link, { address, embed: false }).href;
          await page.waitForURL(destination);
          expect(calls).toEqual({ previews: 1, redemptions: 1 });
          expect(await home.pending()).toEqual([]);
          expect(await home.spaces()).toMatchObject([{
            did: didFromDigest(Uint8Array.fromHex(server.space)),
            role: "writer",
          }]);
        } finally {
          await driver.close();
        }
      });
    }, installBuild("../shell/src/row/start.ts"));
  });

  for (const preview of [true, false]) {
    it(
      preview
        ? "previews and joins without an instance in the invitation link"
        : "joins directly without an instance in the invitation link",
      async () => {
        const owner = new SigningKey();
        const seed = crypto.getRandomValues(new Uint8Array(32));
        const guest = new SigningKey(seed);
        await withDirectory(owner, guest.did, async (server, _, dir) => {
          const link = await invite(server, owner);
          link.searchParams.delete("instance");
          const address = link.searchParams.get("address")!.replace(
            /~space$/,
            "~root",
          );
          const path = dirname(dir) + "/guest.key";
          await Deno.writeFile(path, seed, { mode: 0o600 });
          await chrome(async (page) => {
            await page.goto(link.href);
            const join = page.getByRole("button", {
              name: "Join",
              exact: true,
            });
            const start = preview
              ? page.getByRole("button", { name: "Preview invitation" })
              : join;
            // A server that cannot be reached leaves the invitation open.
            const description = server.url + "/.well-known/cf-server";
            await page.route(description, (route) => route.abort());
            await start.click();
            await page.getByText(/^Invitation unavailable/).waitFor();
            await page.unroute(description);
            await start.click();
            expect(page.url()).toBe(server.url + "/join");
            await page.getByLabel("Identity key file").setInputFiles(path);
            if (preview) {
              await page.getByText(/Join as writer|Invitation unavailable/)
                .waitFor();
              expect(await page.locator("pre").innerText()).toContain(
                "Role writer",
              );
              await join.click();
            }
            await page.waitForURL(
              rowLocation(link, { address, embed: false }).href,
            );
          });
        }, install);
      },
    );
  }

  it("opens the owner's member, source and history panels on a signed space", async () => {
    const seed = crypto.getRandomValues(new Uint8Array(32));
    const owner = new SigningKey(seed);
    await withDirectory(owner, owner.did, async (server, _, dir) => {
      const link = await invite(server, owner);
      const address = link.searchParams.get("address")!.replace(
        /~space$/,
        "~root",
      );
      const route = rowLocation(link, {
        address,
        embed: false,
        panel: "members",
      });
      const path = dirname(dir) + "/identity.key";
      await Deno.writeFile(path, seed, { mode: 0o600 });
      await chrome(async (page) => {
        await page.goto(route.href);
        await page.getByLabel("Identity key file").setInputFiles(path);
        await page.getByRole("button", { name: "Withdraw" }).waitFor();
        expect(await page.locator("main").innerText()).toContain(
          "Join as writer",
        );
        const minutes = page.getByLabel("Lifetime in minutes");
        const inviteLink = page.getByRole("button", {
          name: "Make single-use link",
        });
        await minutes.fill("");
        await inviteLink.click();
        await page.getByText("Enter a positive invitation lifetime in minutes.")
          .waitFor();
        await minutes.fill("1.000123");
        await page.getByLabel("Role", { exact: true }).selectOption("3");
        await page.getByLabel("Space name", { exact: true }).fill("Bakery");
        await page.getByLabel("Inviter name", { exact: true }).fill("Zoë");
        await inviteLink.click();
        const review = await page.getByRole("dialog").innerText();
        expect(review).toContain("owner");
        expect(review).toContain("Bakery");
        expect(review).toContain("Zoë");
        await page.getByRole("dialog").getByRole("button", { name: "Cancel" })
          .click();
        await page.getByRole("link", { name: "Inspector" }).click();
        await page.getByRole("button", { name: "Show source history" })
          .waitFor();
        await page.getByRole("link", { name: "History" }).click();
        await page.getByLabel("History position").waitFor();
      });
    }, installBuild("../shell/src/row/start.ts"));
  });

  it("discovers the deployment once while the shell module is in flight", async () => {
    const owner = new SigningKey();
    await withDirectory(owner, owner.did, async (server) => {
      await chrome(async (page) => {
        await page.context().addCookies([{
          name: "session",
          value: "example",
          url: server.url,
        }]);
        const description = server.url + "/.well-known/cf-server";
        let requests = 0;
        page.on("request", (request) => {
          if (request.url() === description) requests++;
        });
        const discovery = page.waitForRequest(description);
        await page.route("**/main.js", async (route) => {
          await discovery;
          await route.continue();
        }, { times: 1 });
        await page.goto(server.url);
        const signIn = page.getByLabel("Identity key file");
        await signIn.waitFor({ state: "attached" });
        expect(await (await discovery).headerValue("cookie")).toBeNull();
        expect(requests).toBe(1);

        await page.route(description, (route) => route.abort(), { times: 1 });
        await page.reload();
        await signIn.waitFor({ state: "attached" });
        expect(requests).toBe(3);

        await page.goto(server.url + "/join");
        expect(requests).toBe(3);
      });
    }, install);
  });

  it("warms local assets and reuses one signed description on update", async () => {
    const owner = new SigningKey();
    await withDirectory(owner, owner.did, async (server, manifest) => {
      const asset = (name: string) =>
        manifest.files.find((file) => file.name === name)!.path;
      const worker = asset("worker.js");
      const wasm = asset("commonfabric_core_wasm.wasm");
      await chrome(async (page) => {
        const requests: string[] = [];
        page.on("request", (request) => requests.push(request.url()));
        await page.route("https://other.invalid/**", (route) => route.abort());
        await page.route(server.url + "/", (route) =>
          route.fulfill({
            contentType: "text/html",
            body: `<!doctype html><base href="https://other.invalid/">
            <script type="module" src="${server.url}${asset("main.js")}"
              data-worker="${worker}" data-wasm="${wasm}"></script>`,
          }), { times: 1 });
        const signIn = page.getByLabel("Identity key file");
        await page.goto(server.url);
        await signIn.waitFor({ state: "attached" });
        expect(requests).toContain(server.url + worker);
        expect(requests).toContain(server.url + wasm);
        expect(requests.every((url) => new URL(url).origin === server.url))
          .toBe(true);

        await page.evaluate(() => history.replaceState({ cfUpdate: true }, ""));
        requests.length = 0;
        await page.reload();
        await signIn.waitFor({ state: "attached" });
        expect(requests.some((url) => url.endsWith("/build-manifest.json")))
          .toBe(true);
        expect(requests.filter((url) => url.endsWith("/.well-known/cf-server")))
          .toHaveLength(1);
      });
    }, install);
  });

  it("requests the worker and the socket before the description arrives", async () => {
    const owner = new SigningKey();
    await withDirectory(owner, owner.did, async (server, manifest) => {
      await chrome(async (page) => {
        await nameAssets(page, server.url, manifest);
        const early = Promise.all([
          page.waitForEvent("websocket"),
          page.waitForEvent("worker"),
        ]);
        let answered = false;
        await page.route("**/.well-known/cf-server", async (route) => {
          await early;
          answered = true;
          await route.continue();
        });
        await page.goto(server.url);
        const [socket, worker] = await early;
        expect(new URL(socket.url()).pathname).toBe("/ws");
        expect(new URL(worker.url()).pathname).toBe(
          manifest.files.find(({ name }) => name === "worker.js")!.path,
        );
        await page.getByLabel("Identity key file").waitFor({
          state: "attached",
        });
        expect(answered).toBe(true);
      });
    }, install);
  });

  it("ends the early worker where the start fails", async () => {
    const owner = new SigningKey();
    await withDirectory(owner, owner.did, async (server, manifest) => {
      await chrome(async (page) => {
        await nameAssets(page, server.url, manifest);
        const started = page.waitForEvent("worker");
        const ended = started.then((worker) =>
          new Promise<void>((resolve) => worker.on("close", () => resolve()))
        );
        await page.route("**/.well-known/cf-server", async (route) => {
          await started;
          await route.fulfill({ json: {} });
        });
        await page.goto(server.url);
        await page.getByText("Invalid description requirements").waitFor();
        await withStuckNet(ended, "End of the early worker");
        expect(page.workers()).toEqual([]);
      });
    }, install);
  });

  it("refuses a build whose main module changes after its verification", async () => {
    const owner = new SigningKey();
    await withDirectory(
      owner,
      owner.did,
      async (server, _, dir) => {
        await chrome(async (page) => {
          await page.goto(server.url);
          await page.getByLabel("Identity key file").waitFor({
            state: "attached",
          });
          const { files } = await replacement(dir);
          const main = files.find((file) => file.name === "main.js")!.path;
          let requests = 0;
          await page.route(
            server.url + main,
            (route) =>
              ++requests === 1 ? route.continue() : route.fulfill({
                contentType: "text/javascript",
                body: 'document.body.textContent = "Altered build running";',
              }),
          );
          await page.evaluate(() =>
            history.replaceState({ cfUpdate: true }, "")
          );
          await page.reload();
          await page.getByText("Build main module refused").waitFor();
          expect(requests).toBe(2);
          expect(await page.getByText("Altered build running").count()).toBe(0);
        });
      },
      install,
      true,
    );
  });

  for (const signedIn of [false, true]) {
    const when = signedIn ? "on a signed-in device" : "at sign-in";

    it(`loads the newest build on \`Reconnect\` ${when}, where the server returns an older page (CONN-21, CONN-25)`, async () => {
      const seed = crypto.getRandomValues(new Uint8Array(32));
      const owner = new SigningKey(seed);
      await withDirectory(
        owner,
        owner.did,
        async (server, _, dir) => {
          const key = dirname(dir) + "/identity.key";
          await Deno.writeFile(key, seed, { mode: 0o600 });
          await chrome(async (page) => {
            let refuses = !signedIn;
            await page.routeWebSocket(/\/ws$/, (socket) => {
              const upstream = socket.connectToServer();
              upstream.onMessage((bytes) => {
                if (!refuses || typeof bytes === "string" || bytes[5] !== 15) {
                  return socket.send(bytes);
                }
                socket.send(Buffer.from(encodeControl({
                  kind: "refused",
                  reason: "update-required",
                  features: [],
                })));
                socket.close();
              });
            });
            const file = page.getByLabel("Identity key file");
            const updated = page.getByText("Replacement running");
            await page.goto(server.url);
            if (signedIn) {
              await file.setInputFiles(key);
              await page.locator(".row-shell").waitFor();
              refuses = true;
            }
            // The new build keeps the older build's page.
            await replacement(dir);
            if (signedIn) await page.reload();
            else await file.setInputFiles(key);
            await updated.waitFor();

            await page.reload();
            if (!signedIn) await file.setInputFiles(key);
            await page.getByText("This page needs another version").waitFor();
            await page.getByRole("button", { name: "Reconnect" }).click();
            await updated.waitFor();
          });
        },
        install,
        true,
      );
    });
  }

  for (
    const end of [
      { kind: "refused", reason: "update-required", features: [] },
      { kind: "closing", reason: "features" },
    ] satisfies EndSession[]
  ) {
    it(
      "loads the verified build on " + end.kind + " " + end.reason,
      async () => {
        const owner = new SigningKey();
        const seed = crypto.getRandomValues(new Uint8Array(32));
        const guest = new SigningKey(seed);
        await withDirectory(
          owner,
          guest.did,
          async (server, _, dir) => {
            const invitation = await invite(server, owner);
            await chrome(async (page) => {
              page.setDefaultTimeout(10000);
              const errors: string[] = [];
              page.on("pageerror", (error) => errors.push(error.message));
              const state = {
                address: invitation.searchParams.get("address")!.replace(
                  /~space$/,
                  "~root",
                ),
                embed: false,
              };
              // Preserve the real server's challenge, origin and subprotocol.
              // Substitute a refusal at welcome or end the authenticated session.
              await page.addInitScript(({ refuse, control }) => {
                const Native = globalThis.WebSocket;
                globalThis.WebSocket = class extends Native {
                  constructor(
                    url: string | URL,
                    protocols?: string | string[],
                  ) {
                    super(url, protocols);
                    const finish = () =>
                      this.dispatchEvent(
                        new MessageEvent("message", {
                          data: Uint8Array.from(control).buffer,
                        }),
                      );
                    if (refuse) {
                      this.addEventListener("message", (event) => {
                        if (new Uint8Array(event.data)[5] === 15) {
                          event.stopImmediatePropagation();
                          finish();
                        }
                      });
                    } else {
                      globalThis.addEventListener("end-session", finish, {
                        once: true,
                      });
                    }
                  }
                };
              }, {
                refuse: end.kind === "refused",
                control: [...encodeControl(end)],
              });
              let sockets = 0;
              page.on("websocket", () => sockets++);
              await page.goto(invitation.href);
              await page.getByText("Join a space").waitFor();
              expect(page.url()).toBe(server.url + "/join");
              expect(sockets).toBe(0);
              const location = rowLocation(invitation, state).href;
              if (end.kind === "closing") {
                await page.getByRole("button", { name: "Preview invitation" })
                  .click();
              } else {
                await page.goto(location);
              }
              await replacement(dir);
              const path = dirname(dir) + "/identity.key";
              await Deno.writeFile(path, seed, { mode: 0o600 });
              await page.getByLabel("Identity key file").setInputFiles(path);
              if (end.kind === "closing") {
                await page.getByText(/Join as writer|Invitation unavailable/)
                  .waitFor();
                const preview = await page.locator("pre").innerText();
                expect(preview).toContain("Role writer");
                expect(preview).toContain("From " + owner.did);
                expect(preview).toContain("Café");
                expect(preview).toContain("Renée");
                expect(await page.evaluate(() => JSON.stringify(localStorage)))
                  .not.toContain(invitation.hash.slice(1));
                // Reload during the same HTTP Date second as the device link.
                const statement =
                  (await page.evaluate(readBrowserDevice)).chain[0];
                const { notBefore } = decodeDelegation(
                  Uint8Array.fromBase64(statement),
                );
                await page.route("**/.well-known/cf-server", async (route) => {
                  const response = await route.fetch();
                  await route.fulfill({
                    response,
                    headers: {
                      ...response.headers(),
                      date: new Date(Number(notBefore)).toUTCString(),
                    },
                  });
                });
                await page.goto(location);
                await page.getByText(
                  "This page does not exist, or you cannot open it.",
                ).waitFor();
                expect(
                  await page.getByRole("link", { name: "History" }).count(),
                )
                  .toBe(1);
                await page.evaluate(() =>
                  dispatchEvent(new Event("end-session"))
                );
              }
              await page.getByText("Replacement running").waitFor();
              expect(
                await page.evaluate(() => history.state.cfUpdate),
              ).toBeUndefined();
              expect(
                await page.evaluate(() => typeof history.state.cfTab),
              ).toBe("string");
              expect(errors).toEqual([]);
            });
          },
          install,
          true,
        );
      },
    );
  }
});
