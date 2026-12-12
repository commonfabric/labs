/** Exercises the shell through HTTP with the headers of a loopback proxy. */

// deno-lint-ignore no-external-import -- Capture the raw browser stream before decoding.
import { Buffer } from "node:buffer";
// deno-lint-ignore no-external-import -- The test counts bytes on a loopback TCP proxy.
import { connect, createServer } from "node:net";

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import type { Page } from "playwright-core";

import { sha256 } from "@commonfabric/content-hash";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

import { developmentOrigins } from "../demo/origins.ts";
import { httpResources, transfers } from "../scripts/browser-transfers.ts";
import { chrome, root, unitOnly } from "./browser.ts";

/** Runs a shell on a fresh loopback port until the visit finishes. */
async function withShell(
  args: string[],
  visit: (local: string) => Promise<void>,
) {
  const child = new Deno.Command(Deno.execPath(), {
    cwd: root,
    args: ["run", "--frozen", "-A", ...args],
    stderr: "piped",
    stdout: "null",
  }).spawn();
  const ready = Promise.withResolvers<string>();
  let log = "";
  const drain = child.stderr.pipeThrough(new TextDecoderStream()).pipeTo(
    new WritableStream({
      write(chunk) {
        log += chunk;
        const match = /Row shell listening on (127\.0\.0\.1:\d+)\n/.exec(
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
  } finally {
    if (log.includes("Row shell listening on")) child.kill("SIGTERM");
    await Promise.all([child.status, drain]);
  }
}

/** Opens the earlier message and toggles its quote in just one session. */
async function expandConversation(page: Page, other: Page) {
  expect(await page.locator("article").count()).toBe(30);
  await page.getByRole("button", { name: "Show earlier messages" }).click();
  await page.locator("article").nth(30).waitFor();
  await page.getByRole("button", { name: "Show quote" }).click();
  const quote = page.locator("blockquote");
  await quote.getByText("The first seedlings are ready.").waitFor();
  expect(await other.locator("blockquote").count()).toBe(0);
  await page.getByRole("button", { name: "Hide quote" }).click();
  await quote.waitFor({ state: "detached" });
}

/** Checks the same gestures after each viewer has adopted the filled view. */
async function visitChat(
  alice: Page,
  bob: Page,
  origin: string,
  reload: boolean,
) {
  const samples = await Promise.all([alice, bob].map(async (page, viewer) => {
    if (reload) await page.reload();
    else await page.goto(origin + "/?viewer=" + viewer);
    await page.locator('body[data-ready="true"]').waitFor();
    const identity = await page.getByLabel("Development identity").inputValue();
    const { resources, total } = await transfers(page);
    const urls = resources.map((entry) => entry.name).sort();
    const bytes = resources.map((entry) => entry.transferSize);
    return { identity, urls, bytes, total };
  }));
  expect(samples[0].identity).not.toBe(samples[1].identity);
  await expandConversation(alice, bob);
  await expandConversation(bob, alice);
  return samples;
}

/** Checks the printed launch command and replaces stale assets before serving. */
async function rebuildFixture(dir: string) {
  await Deno.mkdir(dir + "/public");
  for (const file of ["main.js", "worker.js", "commonfabric_core_wasm.wasm"]) {
    await Deno.writeTextFile(dir + "/public/" + file, "stale");
  }
  const result = await runDenoCommandWithTemporaryLock({
    root: fromFileUrl(root),
    args: (lock) => [
      "run",
      "--frozen",
      "--lock=" + lock,
      "-A",
      "runtime/row-client/scripts/build-browser.ts",
      "runtime/row-client/integration/fixture.tsx",
      dir,
      "--cache-assets",
    ],
  });
  const decoder = new TextDecoder();
  if (!result.success) throw new Error(decoder.decode(result.stderr));
  const config = dir + "/server.json";
  const command = [
    fromFileUrl(new URL("../demo/serve.ts", import.meta.url)),
    "--cache-assets",
    "--dev-principals",
    "2",
    config,
  ];
  expect(decoder.decode(result.stdout).trimEnd().split("\n").at(-1)).toBe(
    command.join(" "),
  );
  expect(await Deno.readTextFile(dir + "/public/index.html")).toContain(
    '<meta name="viewport" content="width=device-width,initial-scale=1">',
  );
  const descriptor = JSON.parse(await Deno.readTextFile(config));
  descriptor.listen = "127.0.0.1:0";
  await Deno.writeTextFile(config, JSON.stringify(descriptor));
  return command;
}

/** Records both directions before Chrome expands the WebSocket payload. */
async function measureChat(
  local: string,
  origin: string,
  compression: boolean,
) {
  const inbound: Buffer[] = [];
  const outbound: Buffer[] = [];
  const proxy = createServer((browser) => {
    const shell = connect(Number(local.split(":")[1]), "127.0.0.1");
    browser.on("error", () => shell.destroy());
    shell.on("error", () => browser.destroy());
    browser.on("close", () => shell.destroy());
    let request = "";
    function headers(chunk: Buffer) {
      request += chunk.toString("latin1");
      if (!request.includes("\r\n\r\n")) return;
      browser.off("data", headers);
      if (request.startsWith("GET /live/")) {
        // Withhold the extension offer only on the baseline connection.
        if (!compression) {
          request = request.replace(/^Sec-WebSocket-Extensions:.*\r\n/im, "");
        }
        browser.on("data", (bytes: Buffer) => outbound.push(bytes));
        shell.on("data", (bytes: Buffer) => inbound.push(bytes));
      }
      shell.write(request, "latin1");
      browser.pipe(shell);
      shell.pipe(browser);
    }
    browser.on("data", headers);
  });
  await new Promise<void>((resolve) => proxy.listen(0, "127.0.0.1", resolve));
  try {
    const address = proxy.address();
    if (!address || typeof address === "string") {
      throw new Error("Missing proxy");
    }
    const errors: string[] = [];
    let sample: {
      extension?: string;
      decoded: number;
      sent: number;
      received: number;
    } | undefined;
    await chrome(async (page) => {
      page.on("pageerror", (error) => errors.push(error.message));
      const opened = page.waitForEvent("websocket");
      await page.goto(origin + "/?viewer=" + Number(compression));
      const socket = await opened;
      socket.on("socketerror", (error) => errors.push(String(error)));
      const delivery = socket.waitForEvent("framereceived");
      await page.getByRole("button", { name: "Show earlier messages" }).click();
      await page.locator("article").nth(30).waitFor();
      const { payload } = await delivery;
      const response = Buffer.concat(inbound);
      const split = response.indexOf("\r\n\r\n");
      const headers = response.subarray(0, split).toString();
      expect(headers).toMatch(/^HTTP\/1.1 101 /);
      expect(headers).toMatch(/^Sec-WebSocket-Protocol: cf-row-v1$/im);
      const extension = /^Sec-WebSocket-Extensions: (.+)$/im.exec(headers)?.[1];
      expect(extension).toBe(
        compression
          ? "permessage-deflate; server_no_context_takeover; client_no_context_takeover"
          : undefined,
      );
      // This gesture sends one binary event and receives one extended-length
      // frame. Count the header and payload, excluding the HTTP upgrade.
      const reply = response.subarray(split + 4);
      const event = Buffer.concat(outbound);
      expect(event[0]).toBe(compression ? 0xc2 : 0x82);
      expect(reply[0]).toBe(compression ? 0xc2 : 0x82);
      expect(reply[1]).toBe(126);
      expect(reply.length).toBe(4 + reply.readUInt16BE(2));
      sample = {
        extension,
        decoded: payload.length,
        sent: event.length,
        received: reply.length,
      };
      await page.getByRole("button", { name: "Show quote" }).click();
      await page.locator("blockquote").getByText(
        "The first seedlings are ready.",
      ).waitFor();
      expect(socket.isClosed()).toBe(false);
    }, ["--host-resolver-rules=MAP demo.localhost 127.0.0.1:" + address.port]);
    expect(errors).toEqual([]);
    if (!sample) throw new Error("Missing conversation frame");
    return sample;
  } finally {
    proxy.close();
  }
}

describe("serve", () => {
  const host = "example.ts.net:8093";
  const origin = "https://" + host;
  const second = "https://example.ts.net:8092";

  it("retains exact authorities from both flags and the descriptor", () => {
    const origins = developmentOrigins([origin, second], [
      "http://[::1]:9000",
      "https://example.test:443",
      "http://127.0.0.1",
    ]);
    expect([...origins.values()]).toEqual([
      "[::1]:9000",
      "example.test:443",
      "127.0.0.1",
      host,
      "example.ts.net:8092",
    ]);
  });

  it("rejects malformed hosts, ports and extra URL components", () => {
    for (
      const invalid of [
        "",
        "*",
        "https://*.example",
        "https://host/",
        "https://host/path",
        "https://host?",
        "https://host#fragment",
        "https://user:pass@host",
        "http://",
        "http://:8090",
        "http://host:",
        "http://host:65536",
        "http://host:bad",
        "http://host:+1",
        "https://host name",
        "https://[invalid]",
        "https://[::1::]",
        "https://127.0.0.999",
        "https://127.1",
        "https://127.0.0.01",
        "https://..",
        "https://bad..host",
        "http://-host",
        "https://host-",
        "https://host\\path",
        "ws://host",
        null,
        19,
      ]
    ) {
      expect(() => developmentOrigins([origin], [invalid])).toThrow(
        "Invalid development origin",
      );
    }
    expect(() => developmentOrigins([], origin)).toThrow("dev_origins");
  });

  describe("loopback listener", { ignore: unitOnly }, () => {
    it("fails startup for an invalid flag or descriptor before starting the native server", async () => {
      const path = await Deno.makeTempFile();
      try {
        for (
          const [cli, file] of [
            ["*", origin],
            ["https://host/path", origin],
            [origin, "https://user:password@host"],
          ]
        ) {
          await Deno.writeTextFile(
            path,
            JSON.stringify({
              listen: "127.0.0.1:0",
              dev_origins: [file],
            }),
          );
          const result = await runDenoCommandWithTemporaryLock({
            root: fromFileUrl(root),
            args: (lock) => [
              "run",
              "--frozen",
              "--lock=" + lock,
              "--allow-read",
              "--allow-env",
              "runtime/row-client/demo/serve.ts",
              "--dev-origin",
              cli,
              path,
            ],
          });
          const error = new TextDecoder().decode(result.stderr);
          expect(result.success).toBe(false);
          expect(error).toContain("Invalid development origin");
          expect(error).not.toContain("password");
        }
      } finally {
        await Deno.remove(path);
      }
    });

    it("serves a prefilled navigation and upgrades only the authorized socket with its cookie", async () => {
      await withShell([
        "runtime/row-client/scripts/home-browser.ts",
        "--serve",
        "--cache-assets",
        "--port",
        "0",
        "--dev-origin",
        origin,
        "--dev-origin",
        second,
      ], async (local) => {
        const base = "http://" + local;
        using client = Deno.createHttpClient({ allowHost: true });
        const request = (path: string, headers: HeadersInit) => {
          const options = { client, headers };
          return fetch(base + path, options);
        };
        const navigate = (host: string) =>
          request("/", {
            host,
            "sec-fetch-mode": "navigate",
            "sec-fetch-dest": "document",
            "sec-fetch-site": "none",
          });
        for (
          const invalid of [
            "evil.example",
            "example.ts.net:8094",
            "127.0.0.1:0",
          ]
        ) {
          const response = await navigate(invalid);
          await response.body?.cancel();
          expect(response.status).toBe(403);
        }
        for (
          const [authority, allowed] of [
            [host, origin],
            [local, second],
            [local, base],
          ]
        ) {
          const response = await navigate(authority);
          expect(response.status).toBe(200);
          const html = await response.text();
          const assets = html.match(/\/assets\/[a-f0-9]{64}\.(?:js|wasm)/g) ??
            [];
          expect(new Set(assets).size).toBe(3);
          for (const path of assets) {
            const asset = await request(path, { host: authority });
            await asset.body?.cancel();
            expect(asset.status).toBe(200);
          }
          const live = /"live":"(\/live\/[\da-f-]+)"/.exec(html)![1];
          const cookie = response.headers.get("set-cookie")!.split(";")[0];
          expect(response.headers.get("set-cookie")).toContain("Path=" + live);
          expect(response.headers.get("set-cookie")).toContain(
            "HttpOnly; SameSite=Strict",
          );
          const upgrade = async (origin: string, token = cookie) => {
            const result = await request(live, {
              host: authority,
              origin,
              cookie: token,
              connection: "Upgrade",
              upgrade: "websocket",
              "sec-websocket-key": crypto.getRandomValues(new Uint8Array(16))
                .toBase64(),
              "sec-websocket-version": "13",
            });
            await result.body?.cancel();
            return result.status;
          };
          expect(await upgrade("https://evil.example")).toBe(403);
          expect(await upgrade(allowed + "/")).toBe(403);
          expect(await upgrade(allowed, "")).toBe(403);
          if (authority === host) {
            expect(await upgrade("http://" + host)).toBe(403);
            expect(await upgrade(second)).toBe(403);
          }
          expect(await upgrade(allowed)).toBe(101);
          expect([403, 404]).toContain(await upgrade(allowed));
        }
      });
    });

    const chat = [
      "runtime/row-client/scripts/fabrichat-browser.ts",
      "--serve",
      "--port",
      "0",
    ];

    it("compresses bidirectional FabriChat gestures in Chrome", async () => {
      const proxy = "http://demo.localhost:8092";
      await withShell([...chat, "--dev-origin", proxy], async (local) => {
        const before = await measureChat(local, proxy, false);
        const after = await measureChat(local, proxy, true);
        console.log({ before, after });
        expect(before.decoded).toBeGreaterThan(10_000);
        expect(before.decoded).toBe(after.decoded);
        expect(before.received).toBeGreaterThanOrEqual(3 * after.received);
      });
    });

    it("serves the complete T-CLIENT-15 conversation without HTTP subresources by default", async () => {
      await withShell(chat, (local) =>
        chrome(async (page) => {
          const response = await page.goto("http://" + local);
          const main = (await response!.text()).split("</main>")[0];
          expect(
            await page.locator('head meta[name="viewport"]').getAttribute(
              "content",
            ),
          )
            .toBe("width=device-width,initial-scale=1");
          expect(main).toContain("Garden club");
          expect(main.match(/<article\b/g)).toHaveLength(30);
          expect(main).toContain("When do we plant?");
          await page.locator('body[data-ready="true"]').waitFor();
          expect(await page.locator("article").count()).toBe(30);
          expect((await transfers(page)).resources).toEqual([]);
        }));
    });

    it("reloads two interactive viewers under 60 KB each at a development origin", async () => {
      // Map the proxy's authority to the ephemeral listener without intercepting
      // requests. Playwright routing disables Chrome's HTTP cache.
      const proxy = "http://demo.localhost:8092";
      await withShell(
        [...chat, "--dev-origin", proxy, "--cache-assets"],
        (local) =>
          chrome(async (alice) => {
            const bob = await alice.context().browser()!.newPage();
            const failed = Promise.withResolvers<never>();
            for (const page of [alice, bob]) {
              page.on("pageerror", failed.reject);
            }

            const visit = (reload: boolean) =>
              Promise.race([
                visitChat(alice, bob, proxy, reload),
                failed.promise,
              ]);

            const cold = await visit(false);
            const warm = await visit(true);
            for (const [viewer, first] of cold.entries()) {
              const next = warm[viewer];
              console.log({
                viewer,
                coldBytes: first.total,
                reloadBytes: next.total,
              });
              expect(new Set(first.urls).size).toBe(3);
              expect(first.urls.map((url) => url.split(".").pop()).sort())
                .toEqual(["js", "js", "wasm"]);
              for (const size of first.bytes) expect(size).toBeGreaterThan(0);
              expect(next.identity).toBe(first.identity);
              expect(next.urls).toEqual(first.urls);
              expect(next.bytes).toEqual([0, 0, 0]);
              expect(next.total).toBeLessThan(60_000);
            }
          }, ["--host-resolver-rules=MAP demo.localhost " + local]),
      );
    });

    it("reuses the immutable modules and core across fresh navigations", async () => {
      const dir = await Deno.makeTempDir();
      try {
        await withShell(
          await rebuildFixture(dir),
          (local) =>
            chrome(async (page) => {
              const base = "http://" + local;
              const ready = page.locator('body[data-ready="true"]');
              const first = await page.goto(base);
              await ready.waitFor({ state: "attached" });
              expect(first?.headers()["cache-control"]).toBe(
                "private, no-store",
              );
              const html = await first!.text();
              const paths =
                html.match(/\/assets\/[a-f0-9]{64}\.(?:js|wasm)/g) ?? [];
              expect(new Set(paths).size).toBe(3);
              using client = Deno.createHttpClient({ allowHost: true });
              const options = {
                client,
                headers: { host: "evil.example" },
              };
              const denied = await fetch(base + paths[0], options);
              await denied.body?.cancel();
              expect(denied.status).toBe(403);
              for (const path of paths) {
                const asset = await fetch(base + path, {
                  headers: { "if-none-match": '"stale"' },
                });
                expect(asset.status).toBe(200);
                expect(asset.headers.get("cache-control")).toBe(
                  "public, max-age=31536000, immutable",
                );
                expect(asset.headers.get("content-type")).toBe(
                  path.endsWith(".wasm")
                    ? "application/wasm"
                    : "text/javascript",
                );
                expect(asset.headers.has("set-cookie")).toBe(false);
                expect(path).toContain(sha256(await asset.bytes()).toHex());
                const validated = await fetch(base + path, {
                  headers: { "if-none-match": asset.headers.get("etag")! },
                });
                expect(validated.status).toBe(304);
                expect(validated.body).toBeNull();
              }
              const next = await page.reload();
              await ready.waitFor({ state: "attached" });
              expect(await next!.headerValue("set-cookie")).not.toBe(
                await first!.headerValue("set-cookie"),
              );
              const main = await page.evaluate(httpResources);
              const worker = await page.workers()[0].evaluate(httpResources);
              expect(main.map((entry) => entry.transferSize)).toEqual([0, 0]);
              expect(worker.map((entry) => entry.transferSize)).toEqual([0]);
            }),
        );
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });
});
