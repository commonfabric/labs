/** Exercises the packaged sign-in screens against a disposable row deployment. */

import { readBrowserDevice } from "./row-device.fixture.ts";
import { expect } from "@std/expect";
import { join } from "@std/path";

// deno-lint-ignore no-external-import -- Decode the displayed words independently of the sign-in helper.
import { mnemonicToEntropy } from "npm:@scure/bip39@^2.2.0";
// deno-lint-ignore no-external-import -- Use the matching English word list.
import { wordlist } from "npm:@scure/bip39@^2.2.0/wordlists/english.js";

import { recoveryPhraseFromSeed } from "@commonfabric/lib-shell/row";
import { describe, it } from "@commonfabric/test-support/test";

import {
  chrome,
  cliBinary,
  packagedAssets,
  run,
  withServer,
} from "../../client/integration/browser.ts";
import { decodeControl, type Open } from "@commonfabric/client/protocol";
import {
  decodeDelegation,
  decodeDetachedDelegation,
  didFromPublicKey,
  encodeDelegation,
  fullScope,
  issueDelegation,
  SigningKey,
} from "../../client/src/identity/mod.ts";
import { rowLocation } from "../src/row/location.ts";

/** Chrome page with an empty profile for each sign-in. */
type Page = Parameters<Parameters<typeof chrome>[0]>[0];

function encoded(seed: Uint8Array) {
  return seed.toBase64({ alphabet: "base64url", omitPadding: true });
}

/** Issues a real key file and provisions its personal directory through the CLI. */
async function withOwner(
  visit: (
    page: Page,
    route: URL,
    seed: Uint8Array<ArrayBuffer>,
    did: string,
  ) => Promise<void>,
) {
  const dir = await Deno.makeTempDir();
  try {
    const assets = await packagedAssets(join(dir, "assets"));
    const cli = await cliBinary();
    const key = join(dir, "owner.key");
    const { did } = JSON.parse(await run(cli, ["keygen", key]));
    const port = Deno.env.get("CF_TEST_PORT") ?? "0";
    await run(cli, [
      "init",
      dir,
      "--listen",
      "127.0.0.1:" + port,
      "--any-creator-limit",
      "1",
      "--creator-key",
      key,
    ]);
    await withServer(cli, ["serve", dir, "--assets", assets], async (host) => {
      await run(cli, [
        "--server",
        "ws://" + host,
        "--key",
        key,
        "--journal-dir",
        join(dir, "journal"),
        "home",
        "setup",
        "patterns/system/home/main.tsx",
      ]);
      const route = rowLocation(new URL("http://" + host), {
        address: "cf://" + host + "/" + did + "/~root",
        embed: false,
      });
      const seed = await Deno.readFile(key);
      try {
        await chrome((page) => visit(page, route, seed, did));
      } finally {
        seed.fill(0);
      }
    });
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
}

/** Verifies the device signature chain and bounds every persisted value. */
async function checkDevice(page: Page, did: string, seed: Uint8Array) {
  const state = await page.evaluate(async () => ({
    local: { ...localStorage },
    session: { ...sessionStorage },
    databases: await indexedDB.databases(),
    dom: document.documentElement.outerHTML,
    fields: Array.from(
      document.querySelectorAll<HTMLInputElement | HTMLTextAreaElement>(
        "input, textarea",
      ),
      (field) => field.value,
    ),
  }));
  const snapshot = JSON.stringify(state);
  for (
    const secret of [
      seed.toHex(),
      seed.toBase64(),
      encoded(seed),
      recoveryPhraseFromSeed(seed),
    ]
  ) {
    expect(snapshot.includes(secret)).toBe(false);
  }
  expect(state.session).toEqual({});
  expect(state.databases.map((d) => d.name)).toContain("cf.row");
  expect(await page.locator("dialog").count()).toBe(0);
  expect(state.local).toEqual({});
  const stored = await page.evaluate(readBrowserDevice);
  expect(stored.principal).toBe(did);
  expect(stored.version).toBe(1);
  expect(stored.deviceSeed).toBeUndefined();
  expect(didFromPublicKey(Uint8Array.fromHex(stored.publicKey!))).not.toBe(did);
  expect(stored.chain).toHaveLength(1);
  const grant = decodeDelegation(Uint8Array.fromBase64(stored.chain[0]));
  expect(grant.expires).toBe(grant.notBefore + 30n * 86_400_000n);
}

function button(page: Page, name: string) {
  return page.getByRole("button", { name, exact: true });
}

function home(page: Page) {
  return page.locator("main").getByRole("heading", { name: "My Spaces" })
    .waitFor();
}

describe("row-auth-browser", () => {
  it("keeps the current device on cancel and renews it with the same owner", async () => {
    await withOwner(async (page, route, seed, did) => {
      const start = BigInt(Date.now()) - 60_000n;
      await page.goto(route.href);
      await page.getByLabel("Identity key file").waitFor();
      const { identity } = await (await fetch(
        new URL("/.well-known/cf-server", route),
      )).json();
      const deviceSeed = crypto.getRandomValues(new Uint8Array(32));
      const device = new SigningKey(deviceSeed);
      const link = issueDelegation(new SigningKey(seed), {
        kind: "represents",
        delegate: device.did,
        server: identity,
        scope: fullScope,
        notBefore: start,
        expires: start + 1_800_000n,
      });
      const storage = {
        "cf.row.device.v1": JSON.stringify({
          principal: did,
          deviceSeed: deviceSeed.toHex(),
          chain: [encodeDelegation(link).toBase64()],
        }),
      };
      await page.evaluate((data) => {
        for (const [name, value] of Object.entries(data)) {
          localStorage.setItem(name, value);
        }
      }, storage);
      await page.reload();
      await page.getByText("Renew access on this device").waitFor();
      await button(page, "Cancel").click();
      await home(page);
      expect(
        await page.evaluate(() => localStorage.getItem("cf.row.device.v1")),
      )
        .toBeNull();
      // The page has replaced the seed with a key the browser holds.
      const migrated = await page.evaluate(readBrowserDevice);
      expect(migrated.deviceSeed).toBeUndefined();
      expect(migrated.publicKey).toBe(device.publicKey.toHex());
      await page.reload();
      await page.getByText("Renew access on this device").waitFor();
      await button(page, "Use Passphrase").click();
      await page.getByLabel("24-word recovery phrase").fill(
        recoveryPhraseFromSeed(seed),
      );
      await button(page, "Sign in with passphrase").click();
      await home(page);
      await checkDevice(page, did, seed);
    });
  });

  it("registers the saved phrase and switches to a different linked owner only on confirmation", async () => {
    await withOwner(async (page, route, owner, did) => {
      await page.context().grantPermissions([
        "clipboard-read",
        "clipboard-write",
      ], { origin: route.origin });
      const opens: Open[] = [];
      page.on("websocket", (socket) => {
        socket.on("framesent", ({ payload }) => {
          if (typeof payload === "string" || payload[5] !== 14) return;
          const control = decodeControl(new Uint8Array(payload));
          if (control.kind === "open") opens.push(control);
        });
      });
      await page.goto(route.href);
      await button(page, "Create New Identity").click();
      const create = button(page, "Create identity & sign in");
      expect(await create.isDisabled()).toBe(true);
      await button(page, "Copy phrase").click();
      await button(page, "Copied").waitFor();
      const phrase = await page.evaluate(async () => {
        const value = await navigator.clipboard.readText();
        await navigator.clipboard.writeText("");
        return value;
      });
      expect(phrase.split(" ")).toHaveLength(24);
      expect(await page.getByText(phrase, { exact: true }).count()).toBe(1);
      const seed = mnemonicToEntropy(phrase, wordlist);
      try {
        const generated = new SigningKey(seed).did;
        expect(await page.locator("dialog code").innerText()).toBe(generated);
        await page.getByLabel("I've saved my recovery phrase").check();
        await create.click();
        await page.getByRole("button", { name: "My Spaces" }).click();
        await page.getByRole("complementary", { name: "My Spaces" }).getByRole(
          "link",
          { name: "Personal space" },
        ).waitFor();
        await page.keyboard.press("Escape");
        await checkDevice(page, generated, seed);
        expect(opens).toHaveLength(1);
        const [first] = opens;
        expect(first.clientKind).toBe("engine");
        expect(first.chain).toHaveLength(1);
        // The delegation travels without its issuer's key, which the `open`
        // holds in `keys`.
        expect(
          decodeDetachedDelegation(
            first.chain[0],
            (issuer) =>
              first.keys?.find((key) => didFromPublicKey(key) === issuer),
          ).issuer,
        ).toBe(generated);
        expect(first.home).toBeDefined();
        const paste = async () => {
          await page.evaluate((key) => {
            location.hash = "k=" + key;
          }, encoded(owner));
          await page.getByText("Sign in with linked key?").waitFor();
          expect(page.url()).toBe(route.href);
          expect(await page.locator("dialog code").allTextContents()).toEqual([
            did,
            generated,
          ]);
        };
        await paste();
        await button(page, "Cancel").click();
        await checkDevice(page, generated, seed);
        await paste();
        await button(page, "Sign in").click();
        await home(page);
        expect(page.url()).toBe(route.href);
        await checkDevice(page, did, owner);
      } finally {
        seed.fill(0);
      }
    });
  });

  it("asks about a link that arrives while sign-in opens its session, and overwrites its key", async () => {
    await withOwner(async (page, route, owner, did) => {
      // Keeps the bytes that the page decodes from a link.
      await page.addInitScript(() => {
        const kept: Uint8Array[] = [];
        Object.assign(globalThis, { decodedLinks: kept });
        const from = Uint8Array.from;
        Uint8Array.from = function (...args: unknown[]) {
          const bytes = Reflect.apply(from, Uint8Array, args);
          if (typeof args[0] === "string") kept.push(bytes);
          return bytes;
        } as typeof Uint8Array.from;
      });
      const seed = crypto.getRandomValues(new Uint8Array(32));
      const other = new SigningKey(seed.slice()).did;
      const socket = new URL("/ws", route);
      socket.protocol = "ws:";
      let opening = Promise.withResolvers<void>();
      let release = Promise.withResolvers<void>();
      await page.routeWebSocket(socket.href, async (ws) => {
        opening.resolve();
        await release.promise;
        ws.connectToServer();
      });
      for (const accepted of [false, true]) {
        opening = Promise.withResolvers();
        release = Promise.withResolvers();
        await page.goto(route.href);
        // The owner is signed in at the end, so the page can open its address.
        const [first, linked] = accepted ? [seed, owner] : [owner, seed];
        await page.getByLabel("Identity key file").setInputFiles({
          name: "identity.key",
          mimeType: "application/octet-stream",
          buffer: Buffer.from(first),
        });
        await opening.promise;
        await page.evaluate((key) => {
          location.hash = "k=" + key;
        }, encoded(linked));
        await page.waitForURL(route.href);
        const question = page.getByText("Sign in with linked key?");
        expect(await question.count()).toBe(0);
        release.resolve();
        await question.waitFor();
        expect(await page.locator("dialog code").allTextContents())
          .toEqual(accepted ? [did, other] : [other, did]);
        await button(page, accepted ? "Sign in" : "Cancel").click();
        await home(page);
        await checkDevice(page, did, owner);
        expect(
          await page.evaluate(() =>
            (globalThis as typeof globalThis & { decodedLinks: Uint8Array[] })
              .decodedLinks.map((bytes) => bytes.every((byte) => byte === 0))
          ),
        ).toEqual([true]);
        if (!accepted) {
          await page.evaluate(async () => {
            for (const { name } of await indexedDB.databases()) {
              indexedDB.deleteDatabase(name!);
            }
            localStorage.clear();
          });
        }
      }
    });
  });

  it("reports malformed links and bad checksums, then opens Home with the owner's phrase", async () => {
    await withOwner(async (page, route, seed, did) => {
      await page.goto(route.origin + "/#k=malformed");
      await page.getByRole("alert").filter({
        hasText: /sign-in link was invalid/,
      }).waitFor();
      expect(page.url()).toBe(route.origin + "/");
      expect(await page.getByLabel("Identity key file").isVisible()).toBe(true);
      await button(page, "Use Passphrase").click();
      const input = page.getByLabel("24-word recovery phrase");
      await input.fill("abandon ".repeat(24));
      await button(page, "Sign in with passphrase").click();
      await page.getByText(/Invalid recovery phrase/).waitFor();
      expect(await page.evaluate(() => localStorage.length)).toBe(0);
      await input.fill(recoveryPhraseFromSeed(seed));
      await button(page, "Sign in with passphrase").click();
      await home(page);
      expect(page.url()).toBe(route.href);
      await checkDevice(page, did, seed);
    });
  });

  it("scrubs framed keys and preserves the target panel when a link is canceled or replaced", async () => {
    await withOwner(async (page, route, seed, did) => {
      route.searchParams.set("panel", "inspector");
      const url = route.href + "#k=" + encoded(seed);
      const host = new URL("/embed-test", route.origin).href;
      await page.route(host, (req) =>
        req.fulfill({
          contentType: "text/html; charset=utf-8",
          body: "<!doctype html><body></body>",
        }));
      await page.goto(host);
      await page.unroute(host);
      await page.evaluate((url) => {
        const frame = document.createElement("iframe");
        frame.src = url;
        document.body.append(frame);
      }, url);
      const frame = page.frameLocator("iframe");
      await frame.getByLabel("Identity key file").waitFor();
      expect(await frame.locator("body").evaluate(() => location.href)).toBe(
        route.href,
      );
      expect(await frame.getByText("Sign in with linked key?").count()).toBe(0);
      await page.goto(url);
      await page.getByText("Sign in with linked key?").waitFor();
      await button(page, "Cancel").click();
      await page.getByLabel("Identity key file").waitFor();
      expect(page.url()).toBe(route.href);
      expect(await page.evaluate(() => localStorage.length)).toBe(0);
      await page.evaluate((key) => {
        location.hash = "k=" + key;
      }, encoded(seed));
      await page.getByText("Sign in with linked key?").waitFor();
      expect(page.url()).toBe(route.href);
      await button(page, "Sign in").click();
      await button(page, "Show source history").waitFor();
      expect(page.url()).toBe(route.href);
      await checkDevice(page, did, seed);
    });
  });

  it("opens Home for a linked device with one connection and one worker", async () => {
    await withOwner(async (page, route, seed) => {
      await page.goto(route.href + "#k=" + encoded(seed));
      await button(page, "Sign in").click();
      await home(page);
      let sockets = 0;
      let workers = 0;
      page.on("websocket", () => sockets++);
      page.on("worker", () => workers++);
      await page.reload();
      await home(page);
      expect(sockets).toBe(1);
      expect(workers).toBe(1);
    });
  });

  it("clears a deep link before confirmation and signs in on its exact route", async () => {
    await withOwner(async (page, route, seed, did) => {
      let sockets = 0;
      let discoveries = 0;
      page.on("websocket", () => sockets++);
      page.on("request", (request) => {
        if (new URL(request.url()).pathname === "/.well-known/cf-server") {
          discoveries++;
        }
      });
      const beforeDiscovery = Promise.withResolvers<string>();
      await page.route("**/.well-known/cf-server", async (request) => {
        beforeDiscovery.resolve(await page.evaluate(() => location.href));
        await request.continue();
      });
      await page.goto(route.href + "#k=" + encoded(seed));
      await page.getByText("Sign in with linked key?").waitFor();
      expect(page.url()).toBe(route.href);
      expect(await beforeDiscovery.promise).toBe(route.href);
      expect(await page.evaluate(() => location.hash)).toBe("");
      expect(await page.locator("dialog code").innerText()).toBe(did);
      expect(await page.evaluate(() => localStorage.length)).toBe(0);
      expect(sockets).toBe(0);
      await button(page, "Sign in").click();
      await home(page);
      expect(sockets).toBe(1);
      expect(discoveries).toBe(1);
      expect(await page.evaluate(() => Object.keys(localStorage))).toEqual([]);
      expect(page.url()).toBe(route.href);
      await checkDevice(page, did, seed);
    });
  });
});
