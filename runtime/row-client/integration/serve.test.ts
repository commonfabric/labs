/** Exercises the shell through HTTP with the headers of a loopback proxy. */

import { expect } from "@std/expect";
import { fromFileUrl } from "@std/path";

import { sha256 } from "@commonfabric/content-hash";
import { runDenoCommandWithTemporaryLock } from "@commonfabric/test-support/isolated-deno";
import { describe, it } from "@commonfabric/test-support/test";

import { developmentOrigins } from "../demo/origins.ts";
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
          const live = /"live":"(\/live\/[\da-f-]+)"/.exec(html)![1];
          const cookie = response.headers.get("set-cookie")!.split(";")[0];
          expect(response.headers.get("set-cookie")).toContain("Path=" + live);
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

    it("reuses the immutable modules and core across fresh navigations", async () => {
      // deno-lint-ignore cf-imports/no-inline-module-import -- The compiler reads the environment outside the unit runner's grants.
      const { build } = await import("../scripts/build-browser.ts");
      const dir = await Deno.makeTempDir();
      try {
        const [entry, ...args] = await build(
          fromFileUrl(new URL("./fixture.tsx", import.meta.url)),
          dir,
          "127.0.0.1:0",
        );
        await withShell(
          [entry, "--cache-assets", ...args],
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
              const transfers = () =>
                (performance.getEntriesByType(
                  "resource",
                ) as PerformanceResourceTiming[])
                  .filter((entry) => entry.name.includes("/assets/"))
                  .map((entry) => entry.transferSize);
              expect(await page.evaluate(transfers)).toEqual([0, 0]);
              expect(await page.workers()[0].evaluate(transfers)).toEqual([0]);
            }),
        );
      } finally {
        await Deno.remove(dir, { recursive: true });
      }
    });
  });
});
